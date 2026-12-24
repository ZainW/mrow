// Faces beyond a slot's own, and text shaped by a plan (pkg/ui/linux/plan_linux.c).
//
// A run whose own face can't draw all of it (another script, an emoji, right-to-left text) is
// shaped in segments: which bytes, in which face, in which direction, in which order across the
// line. Deciding that is `ui.engine.text_plan` in text/plan.blood, which this file calls. What is
// here is what only C can reach: Fontconfig's sorted set for a family and language and each
// face's coverage, handed to the planner when it asks, and HarfBuzz shaping each segment of the
// plan it answers with. The shaper (text_linux.c) and the measurer (wgpu_linux.c) both shape
// through `ui_plan_shape`, so a width, a caret and a drawn line come from the same glyphs.
#define _POSIX_C_SOURCE 200809L
#include "ui_linux.h"
#include "plan_linux.h"
#if UI_LINUX_HAS_TEXT
UI_LINUX_DEP_LIB("harfbuzz");
UI_LINUX_DEP_LIB("fontconfig");
UI_LINUX_DEP_LIB("freetype");
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <fontconfig/fontconfig.h>
#include <fontconfig/fcfreetype.h>
#include FT_TRUETYPE_TABLES_H

#define BOOK_CAP 1024u

typedef struct {
    UiBookFace  face;
    FcCharSet  *cs;
    bool        cs_tried;
} BookEntry;

// The book only grows: a face's number stays its number for the life of the process, so the
// planner can keep what it learned about it.
static pthread_mutex_t g_book_mu = PTHREAD_MUTEX_INITIALIZER;
static BookEntry       g_book[BOOK_CAP];
static uint32_t        g_book_n;

static UiPlanFn  g_plan;
static UiStopsFn g_stops;
// The planner keeps its tables in a box of its own, made when the first window opens; this is
// that box's number. One call at a time: the box is taken while a call runs.
static pthread_mutex_t g_plan_mu = PTHREAD_MUTEX_INITIALIZER;
static uint64_t        g_plan_box;

static uint32_t book_add_locked(const char *path, int index, uint16_t wght, const FcCharSet *cs, const char *family, uint8_t flags) {
    if (!path || !path[0] || strlen(path) >= UI_BOOK_PATH_CAP) return 0u;
    for (uint32_t i = 0; i < g_book_n; i++) {
        const UiBookFace *f = &g_book[i].face;
        if (f->index == index && f->st.wght == wght && strcmp(f->path, path) == 0) return i + 1u;
    }
    if (g_book_n >= BOOK_CAP) return 0u;
    BookEntry *e = &g_book[g_book_n];
    memset(e, 0, sizeof(*e));
    snprintf(e->face.path, sizeof(e->face.path), "%s", path);
    e->face.index = index;
    e->face.st.wght = wght;
    e->face.flags = flags;
    if (family) snprintf(e->face.family, sizeof(e->face.family), "%s", family);
    if (cs) {
        e->cs = FcCharSetCopy((FcCharSet *)cs);
        e->cs_tried = true;
    }
    return ++g_book_n;
}

// What FreeType and the OS/2 table say of a face file the app registered: whether it is
// monospaced, has serifs, or carries colour.
static uint8_t file_flags(FT_Face face) {
    uint8_t flags = 0u;
    if (FT_IS_FIXED_WIDTH(face)) flags |= UI_BOOK_MONO;
    if (FT_HAS_COLOR(face)) flags |= UI_BOOK_COLOR;
    if (!FT_IS_SCALABLE(face)) flags |= UI_BOOK_STRIKES;
    const TT_OS2 *os2 = (const TT_OS2 *)FT_Get_Sfnt_Table(face, FT_SFNT_OS2);
    if (os2 && os2->version != 0xFFFFu && os2->panose[0] == 2u && os2->panose[1] >= 2u && os2->panose[1] <= 10u) {
        flags |= UI_BOOK_SERIF;
    }
    return flags;
}

uint32_t ui_book_of_file(FT_Face face, const char *path, int index) {
    if (!face || !path) return 0u;
    pthread_mutex_lock(&g_book_mu);
    uint32_t id = 0u;
    for (uint32_t i = 0; i < g_book_n && id == 0u; i++) {
        const UiBookFace *f = &g_book[i].face;
        if (f->index == index && f->st.wght == 0u && strcmp(f->path, path) == 0) id = i + 1u;
    }
    if (id == 0u) id = book_add_locked(path, index, 0u, NULL, face->family_name, file_flags(face));
    pthread_mutex_unlock(&g_book_mu);
    return id;
}

const UiBookFace *ui_book_face(uint32_t id) {
    // Entries never move or change once made, so a pointer to one outlives the lock.
    pthread_mutex_lock(&g_book_mu);
    const UiBookFace *f = (id >= 1u && id <= g_book_n) ? &g_book[id - 1u].face : NULL;
    pthread_mutex_unlock(&g_book_mu);
    return f;
}

bool ui_plan_ready(void) {
    return g_plan != NULL && g_plan_box != 0uLL;
}

uint64_t ui_plan_hook(const uint8_t *name, uint64_t name_len, uint64_t addr) {
    if (!name) return 0uLL;
    pthread_mutex_lock(&g_plan_mu);
    uint64_t got = 1uLL;
    if (name_len == 4u && memcmp(name, "plan", 4u) == 0) g_plan = (UiPlanFn)(uintptr_t)addr;
    else if (name_len == 5u && memcmp(name, "stops", 5u) == 0) g_stops = (UiStopsFn)(uintptr_t)addr;
    else if (name_len == 3u && memcmp(name, "box", 3u) == 0) g_plan_box = addr;
    else if (name_len == 4u && memcmp(name, "box?", 4u) == 0) got = g_plan_box != 0uLL ? 1uLL : 0uLL;
    else got = 0uLL;
    pthread_mutex_unlock(&g_plan_mu);
    return got;
}

// --- What the planner asks for ---------------------------------------------------------------

// Fontconfig's sorted set for a generic family (0 sans-serif, 1 serif, 2 monospace, 3 emoji) in
// a language ("" for the machine's own), weight and slant: the faces Fontconfig would fall back
// to, best first, each one adding coverage the ones before it lack. Writes their book numbers.
uint64_t blood_linux_text_sorted(uint64_t generic, const uint8_t *lang, size_t lang_len, uint64_t wght, uint64_t slant, uint32_t *out, size_t cap) {
    static const char *const names[4] = { "sans-serif", "serif", "monospace", "emoji" };
    if (!out || cap == 0u || generic > 4u || lang_len >= (generic == 4u ? 256u : 32u) || !FcInit()) return 0uLL;
    FcPattern *pat = FcPatternCreate();
    if (!pat) return 0uLL;
    if (generic == 4u) {
        // Families by name, a comma between them, in the order they are wanted in.
        char list[256];
        memcpy(list, lang ? lang : (const uint8_t *)"", lang_len);
        list[lang_len] = '\0';
        for (char *name = list; name && *name;) {
            char *comma = strchr(name, ',');
            if (comma) *comma = '\0';
            if (*name) FcPatternAddString(pat, FC_FAMILY, (const FcChar8 *)name);
            name = comma ? comma + 1 : NULL;
        }
    } else {
        FcPatternAddString(pat, FC_FAMILY, (const FcChar8 *)names[generic]);
    }
    if (generic != 4u && lang && lang_len > 0u) {
        char tag[32];
        memcpy(tag, lang, lang_len);
        tag[lang_len] = '\0';
        FcPatternAddString(pat, FC_LANG, (const FcChar8 *)tag);
    }
    if (wght >= 1u && wght <= 1000u) FcPatternAddInteger(pat, FC_WEIGHT, (int)FcWeightFromOpenTypeDouble((double)wght));
    if (slant != 0u) FcPatternAddInteger(pat, FC_SLANT, FC_SLANT_ITALIC);
    if (generic == 3u) FcPatternAddBool(pat, FC_COLOR, FcTrue);
    FcConfigSubstitute(NULL, pat, FcMatchPattern);
    FcDefaultSubstitute(pat);
    FcResult res = FcResultNoMatch;
    FcFontSet *set = FcFontSort(NULL, pat, FcTrue, NULL, &res);
    uint64_t n = 0uLL;
    if (set) {
        pthread_mutex_lock(&g_book_mu);
        for (int i = 0; i < set->nfont && n < cap; i++) {
            FcPattern *m = set->fonts[i];
            FcChar8 *file = NULL, *family = NULL;
            FcCharSet *cs = NULL;
            int index = 0;
            FcBool color = FcFalse, scalable = FcFalse, variable = FcFalse;
            if (FcPatternGetString(m, FC_FILE, 0, &file) != FcResultMatch || !file) continue;
            if (FcPatternGetCharSet(m, FC_CHARSET, 0, &cs) != FcResultMatch || !cs) continue;
            if (FcPatternGetInteger(m, FC_INDEX, 0, &index) != FcResultMatch) index = 0;
            (void)FcPatternGetString(m, FC_FAMILY, 0, &family);
            (void)FcPatternGetBool(m, FC_COLOR, 0, &color);
            (void)FcPatternGetBool(m, FC_SCALABLE, 0, &scalable);
            (void)FcPatternGetBool(m, FC_VARIABLE, 0, &variable);
            // A bitmap face without colour (a console font) has one size and no place here.
            if (!scalable && !color) continue;
            int spacing = FC_PROPORTIONAL;
            (void)FcPatternGetInteger(m, FC_SPACING, 0, &spacing);
            uint8_t flags = (uint8_t)((color ? UI_BOOK_COLOR : 0u) | (!scalable ? UI_BOOK_STRIKES : 0u) |
                                      (spacing >= FC_MONO ? UI_BOOK_MONO : 0u));
            // A variable file is every weight at once: the weight asked for is part of which face this is.
            uint16_t at = (variable && wght >= 1u && wght <= 1000u) ? (uint16_t)wght : 0u;
            uint32_t id = book_add_locked((const char *)file, index, at, cs, (const char *)family, flags);
            if (id != 0u) out[n++] = id;
        }
        pthread_mutex_unlock(&g_book_mu);
        FcFontSetSortDestroy(set);
    }
    FcPatternDestroy(pat);
    return n;
}

// Which of the 256 code points of `page` (code point >> 8) face `id` has: four words, low bit first.
uint64_t blood_linux_text_page(uint64_t id, uint64_t page, uint64_t *out, size_t cap) {
    if (!out || cap < 4u || page > 0x10FFu) return 0uLL;
    out[0] = out[1] = out[2] = out[3] = 0uLL;
    pthread_mutex_lock(&g_book_mu);
    if (id < 1u || id > g_book_n) {
        pthread_mutex_unlock(&g_book_mu);
        return 0uLL;
    }
    BookEntry *e = &g_book[id - 1u];
    if (!e->cs && !e->cs_tried) {
        // A face the app registered by file: Fontconfig reads its coverage from the file itself.
        e->cs_tried = true;
        int count = 0;
        FcPattern *q = FcInit() ? FcFreeTypeQuery((const FcChar8 *)e->face.path, (unsigned int)e->face.index, NULL, &count) : NULL;
        FcCharSet *cs = NULL;
        if (q && FcPatternGetCharSet(q, FC_CHARSET, 0, &cs) == FcResultMatch && cs) e->cs = FcCharSetCopy(cs);
        if (q) FcPatternDestroy(q);
    }
    if (e->cs) {
        FcChar32 base = (FcChar32)page << 8;
        for (uint32_t i = 0; i < 256u; i++) {
            if (FcCharSetHasChar(e->cs, base + i)) out[i >> 6] |= 1uLL << (i & 63u);
        }
    }
    pthread_mutex_unlock(&g_book_mu);
    return 4uLL;
}

// Face `id`'s family name into `name`, and its flags (UI_BOOK_*) above bit 32 of the answer,
// whose low half is the name's length.
uint64_t blood_linux_text_face(uint64_t id, uint8_t *name, size_t cap) {
    const UiBookFace *f = ui_book_face((uint32_t)id);
    if (!f) return 0uLL;
    size_t n = strlen(f->family);
    if (n > cap) n = cap;
    if (name && n > 0u) memcpy(name, f->family, n);
    return ((uint64_t)f->flags << 32) | (uint64_t)n | (1uLL << 63);
}

// --- Shaping by a plan -------------------------------------------------------------------------

// The style a run's own face is in, for the faces that stand in for it: its weight and whether
// it slants.
uint32_t ui_plan_style(FT_Face face, const UiFaceStyle *st) {
    uint32_t wght = st ? st->wght : 0u;
    if (wght == 0u && face) {
        const TT_OS2 *os2 = (const TT_OS2 *)FT_Get_Sfnt_Table(face, FT_SFNT_OS2);
        if (os2 && os2->version != 0xFFFFu) wght = os2->usWeightClass;
    }
    if (wght < 1u || wght > 1000u) wght = 400u;
    bool slant = (st && st->oblique) || (face && (face->style_flags & FT_STYLE_FLAG_ITALIC) != 0);
    return wght | (slant ? 0x10000u : 0u);
}

uint32_t ui_plan_shape(
    hb_buffer_t *buf, UiPlanFontFn font, void *ctx, uint32_t primary, uint32_t style,
    const uint8_t *s, uint32_t len, uint32_t base, UiPlanGlyph *out, uint32_t cap, float *width_px, bool *rtl
) {
    if (width_px) *width_px = 0.0f;
    if (rtl) *rtl = false;
    if (!ui_plan_ready() || !buf || !font || !s || len == 0u || !out || cap == 0u || primary == 0u) return 0u;
    uint32_t segs[UI_PLAN_SEGS * 4u];
    pthread_mutex_lock(&g_plan_mu);
    uint64_t got = g_plan(s, (size_t)len, (uint64_t)primary, (uint64_t)style, (uint64_t)base, g_plan_box, segs, UI_PLAN_SEGS * 4u);
    pthread_mutex_unlock(&g_plan_mu);
    uint32_t nseg = (uint32_t)(got & 0xFFFFFFFFu);
    if (nseg == 0u || nseg > UI_PLAN_SEGS) return 0u;
    if (rtl) *rtl = ((got >> 32) & 1u) != 0u;
    int hb_len = len > 0x7FFFFFFFu ? 0x7FFFFFFF : (int)len;
    uint32_t n = 0u;
    float w = 0.0f, cell_px = -1.0f;
    for (uint32_t i = 0; i < nseg && n < cap; i++) {
        uint32_t off = segs[i * 4u], slen = segs[i * 4u + 1u], face = segs[i * 4u + 2u], level = segs[i * 4u + 3u] & 0xFFu;
        uint32_t cells = (segs[i * 4u + 3u] >> 8) & 0xFFu;
        if (slen == 0u || off >= len || slen > len - off) continue;
        UiPlanFont pf = { 0 };
        if (!font(ctx, face == primary ? 0u : face, &pf) || !pf.hb) {
            // A face that won't open leaves its bytes to the run's own face.
            if (!font(ctx, 0u, &pf) || !pf.hb) continue;
        }
        hb_buffer_clear_contents(buf);
        hb_buffer_add_utf8(buf, (const char *)s, hb_len, off, (int)slen);
        hb_buffer_set_direction(buf, (level & 1u) ? HB_DIRECTION_RTL : HB_DIRECTION_LTR);
        hb_buffer_guess_segment_properties(buf);
        hb_shape(pf.hb, buf, pf.feats, pf.nfeat);
        unsigned int count = 0;
        const hb_glyph_info_t *info = hb_buffer_get_glyph_infos(buf, &count);
        const hb_glyph_position_t *pos = hb_buffer_get_glyph_positions(buf, &count);
        uint32_t first = n;
        for (unsigned int g = 0; g < count && n < cap; g++) {
            UiPlanGlyph *o = &out[n++];
            o->gid = info[g].codepoint;
            o->cluster = info[g].cluster;
            o->adv = (float)pos[g].x_advance / 64.0f * pf.k;
            o->dx = (float)pos[g].x_offset / 64.0f * pf.k;
            o->dy = (float)pos[g].y_offset / 64.0f * pf.k;
            o->tag = pf.tag;
            o->level = (uint8_t)level;
        }
        if (cells > 0u) {
            // On a fixed-pitch line each cluster of this segment has `cells` of the run's own
            // cells, its glyphs in the middle of them.
            if (cell_px < 0.0f) {
                UiPlanFont own = { 0 };
                hb_codepoint_t space = 0;
                cell_px = 0.0f;
                if (font(ctx, 0u, &own) && own.hb && hb_font_get_nominal_glyph(own.hb, ' ', &space)) {
                    cell_px = (float)hb_font_get_glyph_h_advance(own.hb, space) / 64.0f * own.k;
                }
            }
            for (uint32_t a = first; cell_px > 0.0f && a < n;) {
                uint32_t b = a + 1u;
                float natural = out[a].adv;
                while (b < n && out[b].cluster == out[a].cluster) natural += out[b++].adv;
                float spare = (float)cells * cell_px - natural;
                for (uint32_t k = a; k < b; k++) out[k].dx += spare * 0.5f;
                out[b - 1u].adv += spare;
                a = b;
            }
        }
        for (uint32_t k = first; pf.track != 0.0f && k < n; k++) {
            if (k + 1u == n || out[k + 1u].cluster != out[k].cluster) out[k].adv += pf.track;
        }
        for (uint32_t k = first; k < n; k++) w += out[k].adv;
    }
    if (width_px) *width_px = w;
    return n;
}

// Caret offsets from glyphs shaped by a plan: the planner turns clusters and advances into the
// x of each byte stop asked for.
uint64_t ui_plan_stops(
    const uint8_t *s, uint32_t len, const UiPlanGlyph *glyphs, uint32_t n, bool rtl, float scale,
    const uint64_t *bytes, uint64_t count, float *out, uint64_t cap
) {
    if (!g_stops || g_plan_box == 0uLL || !s || !glyphs || n == 0u || !bytes || !out || count == 0u || cap < count || !(scale > 0.0f)) return 0uLL;
    uint32_t *clusters = malloc((size_t)n * sizeof(uint32_t));
    float *advances = malloc((size_t)n * sizeof(float));
    uint8_t *levels = malloc((size_t)n);
    uint64_t wrote = 0uLL;
    if (clusters && advances && levels) {
        for (uint32_t i = 0; i < n; i++) {
            clusters[i] = glyphs[i].cluster;
            advances[i] = glyphs[i].adv / scale;
            levels[i] = glyphs[i].level;
        }
        pthread_mutex_lock(&g_plan_mu);
        wrote = g_stops(s, (size_t)len, clusters, (size_t)n, advances, (size_t)n, levels, (size_t)n, rtl ? 1uLL : 0uLL, g_plan_box, bytes, (size_t)count, out, (size_t)count);
        pthread_mutex_unlock(&g_plan_mu);
    }
    free(clusters);
    free(advances);
    free(levels);
    return wrote == count ? count : 0uLL;
}

#else

bool ui_plan_ready(void) { return false; }
uint64_t ui_plan_hook(const uint8_t *name, uint64_t name_len, uint64_t addr) { (void)name; (void)name_len; (void)addr; return 0uLL; }
uint64_t blood_linux_text_sorted(uint64_t generic, const uint8_t *lang, size_t lang_len, uint64_t wght, uint64_t slant, uint32_t *out, size_t cap) {
    (void)generic; (void)lang; (void)lang_len; (void)wght; (void)slant; (void)out; (void)cap;
    return 0uLL;
}
uint64_t blood_linux_text_page(uint64_t id, uint64_t page, uint64_t *out, size_t cap) {
    (void)id; (void)page; (void)out; (void)cap;
    return 0uLL;
}
uint64_t blood_linux_text_face(uint64_t id, uint8_t *name, size_t cap) {
    (void)id; (void)name; (void)cap;
    return 0uLL;
}

#endif
