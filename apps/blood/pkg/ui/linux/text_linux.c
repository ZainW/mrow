// HarfBuzz + FreeType + Fontconfig text for ui on Linux (pkg/ui/linux/text_linux.c): TextRuns
// shaped into 32-byte GlyphInst against one R8 2048x2048 atlas in 4 subpixel bins, the same
// instances, clip rects and layout rules metal_mac.m makes with CoreText (single lines centred on
// their rect with an ellipsis when they overflow it, and runs taller than 2.2 lines wrapped at
// 1.0 times the face's line height with no paragraph spacing).
#define _POSIX_C_SOURCE 200809L
#include "ui_linux.h"
#include "../ui_ime.h"
#include "../ui_clips.h"
#if UI_LINUX_HAS_TEXT
UI_LINUX_DEP_LIB("harfbuzz");
UI_LINUX_DEP_LIB("fontconfig");
UI_LINUX_DEP_LIB("freetype");
#include <dlfcn.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <fontconfig/fontconfig.h>
#include "fc_linux.h"
#include <ft2build.h>
#include FT_FREETYPE_H
#include FT_MODULE_H
#include FT_TRUETYPE_TABLES_H
#include <hb.h>
#include <hb-ft.h>
#include "face_style_linux.h"
#include "hb_linux.h"
#include "plan_linux.h"

// Words in the scripts that put no space between them come from the system's ICU, opened the first
// time one is asked about, as Rune's segmenter/unix.rs does: `libicuuc.so.<version>`, whose names
// end in the version, else the bare one. Without it a run stays one word.
typedef struct {
    void   *(*open)(int32_t kind, const char *locale, const uint16_t *text, int32_t n, int32_t *status);
    int32_t (*next)(void *it);
    void    (*close)(void *it);
} WordBreaker;

static bool word_syms(void *lib, unsigned version, WordBreaker *out) {
    static const char *const names[3] = { "ubrk_open", "ubrk_next", "ubrk_close" };
    void *found[3];
    for (int i = 0; i < 3; i++) {
        char name[32];
        if (version) snprintf(name, sizeof name, "%s_%u", names[i], version);
        else snprintf(name, sizeof name, "%s", names[i]);
        found[i] = dlsym(lib, name);
        if (!found[i]) return false;
    }
    memcpy(&out->open, &found[0], sizeof found[0]);
    memcpy(&out->next, &found[1], sizeof found[1]);
    memcpy(&out->close, &found[2], sizeof found[2]);
    return true;
}

static const WordBreaker *word_breaker(void) {
    static WordBreaker api;
    static int state = 0;
    if (state) return state > 0 ? &api : NULL;
    state = -1;
    for (unsigned v = 85u; v >= 57u; v--) {
        char name[32];
        if (v > 57u) snprintf(name, sizeof name, "libicuuc.so.%u", v);
        else snprintf(name, sizeof name, "libicuuc.so");
        void *lib = dlopen(name, RTLD_LAZY | RTLD_LOCAL);
        if (!lib) continue;
        if ((v > 57u && word_syms(lib, v, &api)) || word_syms(lib, 0u, &api)) { state = 1; return &api; }
        dlclose(lib);
    }
    return NULL;
}

#define WORDS_CAP  4096u
#define WORDS_PART 23u

// Where the words of `text`, a run in one such script, end: bit i stands for the letter
// `part * WORDS_PART + i`, set when a word ends just before it. One more than that, so an answer
// is never 0, which a measurement that failed is.
float blood_linux_words(const uint8_t *text, uint64_t n, uint32_t part) {
    if (!text || n == 0u || n > WORDS_CAP) return 1.0f;
    const WordBreaker *api = word_breaker();
    if (!api) return 1.0f;
    static uint16_t units[WORDS_CAP];
    static uint32_t letter[WORDS_CAP];
    uint32_t len = 0u, count = 0u, first = 0u;
    for (uint64_t at = 0u; at < n;) {
        uint32_t c = text[at], more = c >= 0xF0u ? 3u : c >= 0xE0u ? 2u : c >= 0xC0u ? 1u : 0u;
        c &= more == 3u ? 0x07u : more == 2u ? 0x0Fu : more == 1u ? 0x1Fu : 0x7Fu;
        at++;
        for (; more && at < n; more--, at++) c = (c << 6) | (text[at] & 0x3Fu);
        if (count == 0u) first = c;
        if (c >= 0x10000u) { letter[len] = count; units[len++] = (uint16_t)(0xD7C0u + (c >> 10)); }
        letter[len] = count;
        units[len++] = (uint16_t)(c >= 0x10000u ? 0xDC00u + (c & 0x3FFu) : c);
        count++;
    }
    const char *locale = first >= 0x0E00u && first < 0x0E80u ? "th" : first >= 0x0E80u && first < 0x0F00u ? "lo"
        : first >= 0x1780u && first < 0x1800u ? "km" : first >= 0x1000u && first < 0x10A0u ? "my" : "ja";
    int32_t status = 0;
    void *it = api->open(1, locale, units, (int32_t)len, &status);
    if (!it || status > 0) { if (it) api->close(it); return 1.0f; }
    uint32_t bits = 0u;
    for (int32_t at = api->next(it); at >= 0; at = api->next(it)) {
        if (at == 0 || (uint32_t)at >= len) continue;
        uint32_t i = letter[at];
        if (i / WORDS_PART == part) bits |= 1u << (i % WORDS_PART);
    }
    api->close(it);
    return (float)(bits + 1u);
}

#define FONT_CACHE   96u
// The glyph map is open-addressed and starts small, doubling as it fills: a window that draws a
// little text does not keep a table sized for a long diff's worth of glyphs.
#define GLYPH_MIN_BITS 11u
#define GLYPH_MAX_BITS 16u
#define SHAPE_INIT_CAP 4096u
#define SHAPE_CAP    4096u
#define SHAPE_CACHE_SETS       128u
#define SHAPE_CACHE_WAYS       4u
#define SHAPE_CACHE_CAP        (SHAPE_CACHE_SETS * SHAPE_CACHE_WAYS)
#define SHAPE_CACHE_MAX_BYTES  512u
#define SHAPE_CACHE_MAX_GLYPHS 256u
_Static_assert((SHAPE_CACHE_SETS & (SHAPE_CACHE_SETS - 1u)) == 0u, "SHAPE_CACHE_SETS must be power of two");
_Static_assert(SHAPE_CACHE_MAX_GLYPHS <= SHAPE_INIT_CAP, "SHAPE_CACHE_MAX_GLYPHS must fit SHAPE_INIT_CAP");
// A wrapped run stops at this many lines: a long comment or log is a few thousand.
#define MAX_LINES    4096u
#define PATH_CAP     1024u
// Largest glyph that fits an empty atlas with its 1 px border under `shelf + dim + 1 < UI_ATLAS_DIM`,
// so an oversized glyph is cached empty instead of triggering an atlas_full reset every frame.
#define GLYPH_MAX_PX        (UI_ATLAS_DIM - 3u)
#define COLOR_GLYPH_MAX_PX  (UI_COLOR_ATLAS_DIM - 3u)
// Above 128 px, keep one raster per glyph instead of four subpixel bins (matches metal_mac.m).
#define GLYPH_SINGLE_BIN_PX 128u
// The fallback face takes the slot after the last registrable one, and the faces of the book
// (plan_linux.c) the slots after that: book face n is slot UI_FACE_SLOTS + n. The color-emoji
// face gets a high slot of its own, past the book's 1024 entries.
#define FALLBACK_SLOT UI_FACE_SLOTS
#define EMOJI_SLOT    (UI_FACE_SLOTS + 2048u)

// Where a face slot's glyphs come from: a font file and the face inside it.
typedef struct {
    char path[PATH_CAP];
    int  index;
    bool set;
    UiFaceStyle st;
} FaceFile;

// A font file at one weight, optical size and pixel size: the FreeType face and HarfBuzz font
// several slots can share. A slot's weight, features and letter spacing live in its style, and
// its slant is a raster transform, so plain, tabular, tracked and slanted slots that resolve to
// the same file at the same weight and size draw from one face.
typedef struct UiTextFace {
    struct UiTextFace *next;
    char       path[PATH_CAP];
    int        index;
    uint32_t   px_q4;
    uint16_t   wght;
    float      pt;
    uint32_t   id;
    uint32_t   refs;
    uint32_t   book;
    FT_Face    ft;
    hb_font_t *hb;
    float      ascent_px;
    float      descent_px;
    float      ascent_fine;
    float      descent_fine;
    float      line_px;
    float      cap_px;
    float      k;
    float      fine;
    bool       color;
    bool       whole;
    FT_Int32   load;
} FaceCore;

// One face slot at one pixel size. key is (slot << 16) | (pixel size in quarter pixels).
typedef struct {
    uint32_t   key;
    FaceCore  *core;
    // The face core and slant, which a glyph raster is keyed by.
    uint64_t   rkey;
    FT_Face    ft;
    hb_font_t *hb;
    float      ascent_px;
    float      descent_px;
    // The face's ascent and descent at this size as its tables give them, not yet on whole
    // pixels (FreeType's above are): what a line's baseline is worked out from (line_base).
    float      ascent_fine;
    float      descent_fine;
    float      line_px;
    float      cap_px;
    uint64_t   last_use;
    bool       used;
    // The slot's style: its features shape with it, and oblique slants its rasters.
    const UiFaceStyle *st;
    uint16_t   size_milli;
    // The face's number in the book of faces, which the planner knows it by.
    uint32_t   book;
    // What a bitmap strike is scaled by to be this size; 1 for an outline face.
    float      k;
    // What `value / 64` from HarfBuzz is multiplied by to be this face's pixels before `k`.
    float      fine;
    bool       color;
    // FT_Load_Glyph's flags for a raster of this face at this size (ui_face_raster_flags).
    FT_Int32   load;
    // Its glyphs are drawn from whole pixels, never from a quarter (ui_face_whole_pens).
    bool       whole;
} SizedFont;

typedef struct {
    uint64_t key;
    uint16_t x, y, w, h;
    int16_t  bx, by;
    bool     used;
    // In the colour atlas, as it is: not coverage for the run's colour.
    bool     color;
} GlyphEntry;

// One shaped glyph: its id in face f (the run's own when NULL), its advance and offsets in pixels.
typedef struct {
    uint32_t   gid;
    uint32_t   cluster;
    float      adv, dx, dy;
    SizedFont *f;
    bool       blank;
} Shaped;

// One cached shaped run: keyed by (font_key, fb_key, byte_len, bytes[0..byte_len]).
// `buf` holds a single allocation: `glyph_count` `Shaped` records followed by `byte_len` UTF-8 bytes.
typedef struct {
    uint64_t hash;
    uint64_t last_use;
    uint32_t font_key;
    uint32_t fb_key;
    uint32_t byte_len;
    uint32_t glyph_count;
    float    width_px;
    void    *buf;
    bool     used;
} ShapeEntry;

static inline const Shaped *shape_entry_glyphs(const ShapeEntry *e) {
    return (const Shaped *)e->buf;
}

static inline const uint8_t *shape_entry_bytes(const ShapeEntry *e) {
    return (const uint8_t *)e->buf + (size_t)e->glyph_count * sizeof(Shaped);
}

struct UiText {
    FT_Library   ft;
    float        scale;
    uint8_t      system_mask;
    bool         fallback_ready;
    FaceFile     faces[UI_FACE_SLOTS];
    FaceFile     fallback;
    FaceFile     emoji;
    SizedFont    fonts[FONT_CACHE];
    SizedFont   *cur_emoji;
    FaceCore    *cores;
    uint32_t     core_seq;
    uint64_t     clock;
    GlyphEntry  *glyphs;
    uint32_t     glyph_cap, glyph_bits, glyph_count;
    uint8_t     *atlas;
    uint32_t     shelf_x, shelf_y, shelf_h;
    uint32_t     dirty_y0, dirty_y1;
    // How far down the atlas any glyph has been written since it was last cleared, and whether
    // the glyph map has any entry: what a reset has to clear, so an untouched atlas stays lazy.
    uint32_t     atlas_max_y;
    bool         glyphs_used;
    // Set when a glyph did not fit: ui_text_begin_frame starts the atlas over.
    bool         atlas_full;
    // Lazily allocated sRGB-premultiplied BGRA8 UI_COLOR_ATLAS_DIM^2 atlas for color emoji glyphs.
    uint8_t     *color_atlas;
    uint32_t     color_shelf_x, color_shelf_y, color_shelf_h;
    uint32_t     color_dirty_y0, color_dirty_y1;
    hb_buffer_t *buf;
    hb_buffer_t *emoji_buf;
    Shaped      *shaped;
    uint32_t     shaped_cap;
    ShapeEntry   shapes[SHAPE_CACHE_CAP];
    UiPlanGlyph  planned[SHAPE_CAP];
    // Whether the line last shaped reads right to left as a whole, and whether a plan shaped it.
    bool         shaped_rtl, shaped_by_plan;
};

static float srgb_to_lin(uint8_t c) {
    float s = (float)c / 255.0f;
    return s <= 0.04045f ? s / 12.92f : powf((s + 0.055f) / 1.055f, 2.4f);
}

// The Fontconfig weight of system weight w (0 regular, 1 medium, 2 semibold, 3 bold).
static int fc_weight(uint32_t w) {
    return w == 0 ? FC_WEIGHT_REGULAR : (w == 1 ? FC_WEIGHT_MEDIUM : (w == 2 ? FC_WEIGHT_SEMIBOLD : FC_WEIGHT_BOLD));
}

static bool fc_find_family(const char *name, int weight, bool exact, FaceFile *out) {
    if (!ui_fc_find_family(name, weight, exact,
                           out->path, sizeof(out->path), &out->index, NULL)) {
        return false;
    }
    out->set = true;
    return true;
}

static void forget_shapes(UiText *t) {
    for (uint32_t i = 0; i < SHAPE_CACHE_CAP; i++) {
        free(t->shapes[i].buf);
    }
    memset(t->shapes, 0, sizeof(t->shapes));
}

static void forget_glyphs(UiText *t) {
    if (t->glyphs_used && t->glyphs) {
        memset(t->glyphs, 0, (size_t)t->glyph_cap * sizeof(t->glyphs[0]));
        t->glyphs_used = false;
    }
    t->glyph_count = 0u;
    if (t->atlas && t->atlas_max_y > 0u) {
        memset(t->atlas, 0, (size_t)t->atlas_max_y * UI_ATLAS_DIM);
        t->atlas_max_y = 0u;
    }
    t->shelf_x = 1; t->shelf_y = 1; t->shelf_h = 0;
    t->dirty_y0 = UI_ATLAS_DIM; t->dirty_y1 = 0;
    t->atlas_full = false;
    t->color_shelf_x = 1; t->color_shelf_y = 1; t->color_shelf_h = 0;
    if (t->color_atlas) {
        memset(t->color_atlas, 0, (size_t)UI_COLOR_ATLAS_DIM * UI_COLOR_ATLAS_DIM * 4u);
        t->color_dirty_y0 = 0; t->color_dirty_y1 = UI_COLOR_ATLAS_DIM;
    } else {
        t->color_dirty_y0 = UI_COLOR_ATLAS_DIM; t->color_dirty_y1 = 0;
    }
}

static void drop_core(UiText *t, FaceCore *c) {
    if (!t || !c || --c->refs != 0u) return;
    FaceCore **pp = &t->cores;
    while (*pp && *pp != c) pp = &(*pp)->next;
    if (*pp) *pp = c->next;
    if (c->hb) hb_font_destroy(c->hb);
    if (c->ft) FT_Done_Face(c->ft);
    free(c);
}

static void drop_font(UiText *t, SizedFont *f) {
    if (f->core) drop_core(t, f->core);
    memset(f, 0, sizeof(*f));
}

static SizedFont *get_font(UiText *t, uint32_t slot, uint16_t size_milli);

UiTextFace *ui_text_face_acquire(UiText *t, uint32_t slot, uint16_t size_milli) {
    if (!t || size_milli == 0u) return NULL;
    if (slot < UI_FACE_SLOTS) {
        if (!(slot == 0u || slot >= UI_FACE_USER) || !t->faces[slot].set) return NULL;
    } else if (slot == FALLBACK_SLOT || !ui_book_face(slot - UI_FACE_SLOTS)) {
        return NULL;
    }
    SizedFont *f = get_font(t, slot, size_milli);
    if (!f || !f->core) return NULL;
    f->core->refs++;
    return f->core;
}

void ui_text_face_release(UiText *t, UiTextFace *f) { drop_core(t, (FaceCore *)f); }
FT_Face ui_text_face_ft(const UiTextFace *f) { return f ? ((const FaceCore *)f)->ft : NULL; }
hb_font_t *ui_text_face_hb(const UiTextFace *f) { return f ? ((const FaceCore *)f)->hb : NULL; }
float ui_text_face_k(const UiTextFace *f) { return f ? ((const FaceCore *)f)->k : 1.0f; }
float ui_text_face_fine(const UiTextFace *f) { return f ? ((const FaceCore *)f)->fine : 1.0f; }
uint32_t ui_text_face_book(const UiTextFace *f) { return f ? ((const FaceCore *)f)->book : 0u; }

// Resolves one system face through Fontconfig the first time it is actually used. A window that
// only draws the app's own registered files never pays for Fontconfig's startup or its matches,
// and one that draws a default face pays for that face alone.
static void ensure_system_slot(UiText *t, uint32_t slot) {
    if (!t || slot >= UI_FACE_USER || (t->system_mask & (1u << slot)) != 0u) return;
    t->system_mask |= (uint8_t)(1u << slot);
    // An app may have registered a face of its own for the body slot (0): that is the face, and
    // Fontconfig is not asked at all.
    if (t->faces[slot].set) return;
    if (slot < 4u) fc_find_family("sans-serif", fc_weight(slot), false, &t->faces[slot]);
    else if (slot == UI_FACE_MONO) fc_find_family("monospace", FC_WEIGHT_REGULAR, false, &t->faces[slot]);
    else if (slot == UI_FACE_LIGHT) fc_find_family("sans-serif", FC_WEIGHT_LIGHT, false, &t->faces[slot]);
    else if (slot == UI_FACE_TABULAR_MONO) fc_find_family("monospace", FC_WEIGHT_REGULAR, false, &t->faces[slot]);
    if (slot == 0u && !t->faces[0].set) fprintf(stderr, "ui text: Fontconfig found no sans-serif face\n");
}

// The face a run borrows for a glyph its own face lacks. Most windows never need it; when they
// do it costs two Fontconfig matches, not the system's whole set.
static void ensure_fallback(UiText *t) {
    if (!t || t->fallback_ready) return;
    t->fallback_ready = true;
    if (!fc_find_family("DejaVu Sans", FC_WEIGHT_REGULAR, true, &t->fallback) &&
        !fc_find_family("Noto Sans", FC_WEIGHT_REGULAR, true, &t->fallback)) {
        ensure_system_slot(t, 0u);
        t->fallback = t->faces[0];
    }
}

UiText *ui_text_create(float scale) {
    UiText *t = calloc(1, sizeof(UiText));
    if (!t) return NULL;
    t->atlas = calloc((size_t)UI_ATLAS_DIM * UI_ATLAS_DIM, 1);
    t->glyph_cap = 1u << GLYPH_MIN_BITS;
    t->glyph_bits = GLYPH_MIN_BITS;
    t->glyphs = calloc(t->glyph_cap, sizeof(t->glyphs[0]));
    t->buf = hb_buffer_create();
    t->emoji_buf = hb_buffer_create();
    if (!t->atlas || !t->glyphs || !hb_buffer_allocation_successful(t->buf) ||
        !hb_buffer_allocation_successful(t->emoji_buf) || FT_Init_FreeType(&t->ft) != 0) {
        ui_text_destroy(t);
        return NULL;
    }
    t->scale = (isfinite(scale) && scale >= 0.25f) ? scale : 1.0f;
    // A face's own instructions move its points up and down only (interpreter 40, FreeType's
    // default), whatever FREETYPE_PROPERTIES says: a raster is then the same on every machine.
    FT_UInt interpreter = 40u;
    (void)FT_Property_Set(t->ft, "truetype", "interpreter-version", &interpreter);
    if (ui_fc_find_emoji(t->emoji.path, sizeof(t->emoji.path), &t->emoji.index, NULL)) {
        t->emoji.set = true;
    }
    t->shelf_x = 1; t->shelf_y = 1; t->shelf_h = 0;
    t->dirty_y0 = UI_ATLAS_DIM; t->dirty_y1 = 0;
    t->color_shelf_x = 1; t->color_shelf_y = 1; t->color_shelf_h = 0;
    t->color_dirty_y0 = UI_COLOR_ATLAS_DIM; t->color_dirty_y1 = 0;
    return t;
}

void ui_text_destroy(UiText *t) {
    if (!t) return;
    for (uint32_t i = 0; i < FONT_CACHE; i++) {
        if (t->fonts[i].used) drop_font(t, &t->fonts[i]);
    }
    while (t->cores) {
        FaceCore *c = t->cores;
        t->cores = c->next;
        if (c->hb) hb_font_destroy(c->hb);
        if (c->ft) FT_Done_Face(c->ft);
        free(c);
    }
    if (t->emoji_buf) hb_buffer_destroy(t->emoji_buf);
    if (t->buf) hb_buffer_destroy(t->buf);
    if (t->ft) FT_Done_FreeType(t->ft);
    forget_shapes(t);
    free(t->glyphs);
    free(t->shaped);
    free(t->atlas);
    free(t->color_atlas);
    free(t);
}

void ui_text_set_scale(UiText *t, float scale) {
    if (!t || !isfinite(scale) || scale < 0.25f || scale == t->scale) return;
    // Faces are sized in pixels, and glyphs rasterized at the old scale would draw at the wrong size.
    t->scale = scale;
    for (uint32_t i = 0; i < FONT_CACHE; i++) {
        if (t->fonts[i].used) drop_font(t, &t->fonts[i]);
    }
    t->cur_emoji = NULL;
    t->atlas_full = true;
    forget_shapes(t);
}

bool ui_text_begin_frame(UiText *t) {
    if (!t || !t->atlas_full) return false;
    forget_glyphs(t);
    return true;
}

bool ui_text_register_face(UiText *t, uint32_t face, const uint8_t *spec, uint64_t spec_len, uint32_t weight) {
    if (!t || face >= UI_FACE_SLOTS || (face != 0u && face < UI_FACE_USER) || !spec || spec_len == 0 || spec_len >= PATH_CAP) return false;
    if (memchr(spec, 0, (size_t)spec_len) != NULL) return false;
    char name[PATH_CAP];
    bool oblique = false;
    spec_len = ui_face_spec_split(spec, spec_len, &oblique);
    memcpy(name, spec, (size_t)spec_len);
    name[spec_len] = 0;
    FaceFile found = { .set = false };
    if (memchr(name, '/', (size_t)spec_len)) {
        // A spec with a slash is a font file; it counts only when FreeType opens a face in it.
        // One file is often registered in many slots (weights, slants, features), so probe a
        // file only once per window: a slot already bound to it proves it opens.
        bool known = false;
        for (uint32_t i = 0; i < UI_FACE_SLOTS && !known; i++) {
            known = t->faces[i].set && strcmp(t->faces[i].path, name) == 0;
        }
        bool opens = known;
        if (!opens) {
            FT_Face probe = NULL;
            if (FT_New_Face(t->ft, name, 0, &probe) == 0) {
                FT_Done_Face(probe);
                opens = true;
            }
        }
        if (opens) {
            snprintf(found.path, sizeof(found.path), "%s", name);
            found.set = true;
            // A variable file is one file for every weight: the slot says which.
            found.st.wght = ui_face_wght(weight);
        }
    } else {
        int w = fc_weight(weight > 3 ? 3 : weight);
        if (ui_fc_resolve_name(name, w, found.path, sizeof(found.path), &found.index, NULL)) {
            found.set = true;
        }
    }
    // Whatever the slot held before, no glyph or sized face made from it is used again.
    for (uint32_t i = 0; i < FONT_CACHE; i++) {
        if (t->fonts[i].used && (t->fonts[i].key >> 16) == face) drop_font(t, &t->fonts[i]);
    }
    t->atlas_full = true;
    forget_shapes(t);
    if (found.set) {
        // The slot's features outlive a rebind to another file.
        UiFaceStyle kept = t->faces[face].st;
        found.st.oblique = oblique;
        found.st.registered = true;
        found.st.nfeat = kept.nfeat;
        found.st.track_pt = kept.track_pt;
        memcpy(found.st.feats, kept.feats, sizeof(kept.feats));
        memcpy(found.st.feats_src, kept.feats_src, sizeof(kept.feats_src));
    }
    t->faces[face] = found;
    return found.set;
}

static bool face_features_same(const UiFaceStyle *a, const UiFaceStyle *b) {
    if (a->track_pt != b->track_pt || a->nfeat != b->nfeat) return false;
    if (a->nfeat > 0u && memcmp(a->feats, b->feats, sizeof(a->feats[0]) * a->nfeat) != 0) return false;
    return memcmp(a->feats_src, b->feats_src, sizeof(a->feats_src)) == 0;
}

bool ui_text_face_features(UiText *t, uint32_t face, const uint8_t *features, uint64_t features_len) {
    if (!t || face < UI_FACE_USER || face >= UI_FACE_SLOTS || (!features && features_len != 0)) return false;
    // A rejected list leaves the slot's features as they were.
    UiFaceStyle next = t->faces[face].st;
    if (!ui_face_parse_features(features, features_len, &next)) return false;
    if (face_features_same(&t->faces[face].st, &next)) return true;
    t->faces[face].st = next;
    forget_shapes(t);
    return true;
}

const UiFaceStyle *ui_text_face_style(const UiText *t, uint32_t face) {
    if (!t || face >= UI_FACE_SLOTS || !t->faces[face].set) return NULL;
    return &t->faces[face].st;
}

// Slot 'slot' at 'size_milli', made on first use and kept in a small LRU; a slot nobody filled
// is the regular sans.
static SizedFont *get_font(UiText *t, uint32_t slot, uint16_t size_milli) {
    // A zero size is the invalid/non-positive sentinel: draw nothing, never clamp up to 6 pt.
    if (!t || size_milli == 0u) return NULL;
    const char *path;
    int index;
    const UiFaceStyle *st;
    const UiBookFace *bf = NULL;
    if (slot == EMOJI_SLOT) {
        if (!t->emoji.set) return NULL;
        path = t->emoji.path; index = t->emoji.index; st = &t->emoji.st;
    } else {
        bf = slot > FALLBACK_SLOT ? ui_book_face(slot - UI_FACE_SLOTS) : NULL;
        if (bf) {
            path = bf->path; index = bf->index; st = &bf->st;
        } else if (slot == FALLBACK_SLOT) {
            ensure_fallback(t);
            if (!t->fallback.set) return NULL;
            path = t->fallback.path; index = t->fallback.index; st = &t->fallback.st;
        } else {
            if (slot < UI_FACE_USER) ensure_system_slot(t, slot);
            if (slot >= UI_FACE_SLOTS || !t->faces[slot].set) { slot = 0; ensure_system_slot(t, slot); }
            if (!t->faces[slot].set) return NULL;
            path = t->faces[slot].path; index = t->faces[slot].index; st = &t->faces[slot].st;
        }
    }
    float pt = (float)size_milli / 64.0f;
    if (pt < UI_FACE_MIN_PT) pt = UI_FACE_MIN_PT;
    float q4 = roundf(pt * t->scale * 4.0f);
    uint32_t px_q4 = q4 < (float)UI_FACE_MIN_PX_Q4 ? UI_FACE_MIN_PX_Q4 : (q4 > 65535.0f ? 65535u : (uint32_t)q4);
    uint32_t key = (slot << 16) | px_q4;
    uint32_t free_ix = FONT_CACHE, cold = FONT_CACHE;
    for (uint32_t i = 0; i < FONT_CACHE; i++) {
        SizedFont *f = &t->fonts[i];
        if (f->used && f->key == key) {
            f->last_use = ++t->clock;
            return f;
        }
        if (!f->used) {
            if (free_ix == FONT_CACHE) free_ix = i;
        } else if (cold == FONT_CACHE || f->last_use < t->fonts[cold].last_use) {
            cold = i;
        }
    }
    // Evicting a sized face leaves the atlas alone: a raster stays keyed by the face core and
    // glyph, and the face made again for that core is the same face.
    SizedFont *f = &t->fonts[free_ix < FONT_CACHE ? free_ix : cold];
    if (f->used) drop_font(t, f);
    uint16_t wght = st ? st->wght : 0u;
    FaceCore *core = NULL;
    for (FaceCore *c = t->cores; c; c = c->next) {
        if (c->px_q4 == px_q4 && c->wght == wght && c->pt == pt && c->index == index &&
            strcmp(c->path, path) == 0) {
            core = c;
            break;
        }
    }
    if (core) {
        core->refs++;
    } else {
        FT_Face face = NULL;
        if (FT_New_Face(t->ft, path, index, &face) != 0) return NULL;
        bool is_color = FT_HAS_COLOR(face) != 0;
        float k = 1.0f;
        if ((slot == EMOJI_SLOT && !is_color) || !ui_ft_set_size(face, px_q4, &k)) {
            FT_Done_Face(face);
            return NULL;
        }
        ui_face_apply_axes(t->ft, face, st, pt);
        hb_font_t *hb = hb_ft_font_create_referenced(face);
        if (!hb) {
            FT_Done_Face(face);
            return NULL;
        }
        if (is_color) hb_ft_font_set_load_flags(hb, FT_LOAD_COLOR | FT_LOAD_DEFAULT);
        core = calloc(1, sizeof(*core));
        if (!core) {
            hb_font_destroy(hb);
            FT_Done_Face(face);
            return NULL;
        }
        snprintf(core->path, sizeof(core->path), "%s", path);
        core->index = index;
        core->px_q4 = px_q4;
        core->wght = wght;
        core->pt = pt;
        core->id = ++t->core_seq;
        core->refs = 1u;
        core->book = bf ? slot - UI_FACE_SLOTS : (slot == EMOJI_SLOT ? 0u : ui_book_of_file(face, path, index));
        core->ft = face;
        core->hb = hb;
        core->k = k;
        core->fine = ui_face_fine_advances(hb, face);
        core->color = is_color;
        core->load = is_color ? (FT_LOAD_COLOR | FT_LOAD_DEFAULT)
                              : ui_face_raster_flags(face, (float)px_q4 * 0.25f);
        core->whole = !core->color && ui_face_whole_pens(face, (float)px_q4 * 0.25f);
        core->ascent_px = (float)face->size->metrics.ascender / 64.0f * k;
        core->descent_px = -(float)face->size->metrics.descender / 64.0f * k;
        core->line_px = fmaxf((float)face->size->metrics.height / 64.0f * k, core->ascent_px + core->descent_px);
        core->ascent_fine = core->ascent_px;
        core->descent_fine = core->descent_px;
        if (FT_IS_SCALABLE(face) && face->units_per_EM > 0u && k == 1.0f) {
            float em_px = (float)px_q4 * 0.25f / (float)face->units_per_EM;
            core->ascent_fine = (float)face->ascender * em_px;
            core->descent_fine = -(float)face->descender * em_px;
        }
        float cap_px = 0.0f;
        if (FT_IS_SCALABLE(face)) {
            const TT_OS2 *os2 = (const TT_OS2 *)FT_Get_Sfnt_Table(face, FT_SFNT_OS2);
            if (os2 && os2->version >= 2u && os2->version != 0xFFFFu && os2->sCapHeight > 0 && face->units_per_EM > 0u) {
                cap_px = (float)FT_MulFix(os2->sCapHeight, face->size->metrics.y_scale) / 64.0f;
            }
            if (!(cap_px > 0.0f)) {
                FT_UInt h_gid = FT_Get_Char_Index(face, 'H');
                if (h_gid != 0u && FT_Load_Glyph(face, h_gid, FT_LOAD_NO_HINTING) == 0) {
                    if (face->glyph->metrics.horiBearingY > 0) {
                        cap_px = (float)face->glyph->metrics.horiBearingY / 64.0f;
                    } else if (face->glyph->metrics.height > 0) {
                        cap_px = (float)face->glyph->metrics.height / 64.0f;
                    }
                }
            }
        }
        core->cap_px = cap_px > 0.0f ? cap_px : 0.0f;
        core->next = t->cores;
        t->cores = core;
    }
    f->key = key;
    f->core = core;
    f->rkey = ((uint64_t)core->id << 1) | ((st && st->oblique) ? 1u : 0u);
    f->st = st;
    f->ft = core->ft;
    f->hb = core->hb;
    f->size_milli = size_milli;
    f->k = core->k;
    f->fine = core->fine;
    f->color = core->color;
    f->load = core->load;
    f->whole = core->whole;
    f->book = core->book;
    f->ascent_px = core->ascent_px;
    f->descent_px = core->descent_px;
    f->ascent_fine = core->ascent_fine;
    f->descent_fine = core->descent_fine;
    f->line_px = core->line_px;
    f->cap_px = core->cap_px;
    f->last_use = ++t->clock;
    f->used = true;
    return f;
}

// Lazily loads the color emoji face matching f's pixel size without evicting f or fb.
static SizedFont *get_emoji_font(UiText *t, SizedFont *f, SizedFont *fb) {
    if (!t || !t->emoji.set || !f) return NULL;
    uint32_t px_q4 = f->key & 0xFFFFu;
    uint32_t want = (EMOJI_SLOT << 16) | px_q4;
    if (t->cur_emoji && t->cur_emoji->used && t->cur_emoji->key == want) return t->cur_emoji;
    f->last_use = ++t->clock;
    if (fb && fb->used) fb->last_use = ++t->clock;
    t->cur_emoji = get_font(t, EMOJI_SLOT, f->size_milli);
    return t->cur_emoji;
}

// Copies or area-averages a FreeType sRGB-premultiplied BGRA8 bitmap into t->color_atlas at
// (ax, ay) of size dw x dh with no temporary heap allocation, clamping B, G, R <= A.
static void blit_bgra_scaled(
    uint8_t *dst_atlas, uint32_t ax, uint32_t ay, uint32_t dw, uint32_t dh,
    const FT_Bitmap *bm, size_t stride
) {
    uint32_t sw = bm->width, sh = bm->rows;
    if (dw == sw && dh == sh) {
        for (uint32_t y = 0; y < dh; y++) {
            size_t srow = (size_t)(bm->pitch >= 0 ? y : sh - 1u - y) * stride;
            const uint8_t *src = bm->buffer + srow;
            uint8_t *dst = dst_atlas + ((size_t)(ay + y) * UI_COLOR_ATLAS_DIM + ax) * 4u;
            for (uint32_t x = 0; x < dw; x++) {
                uint8_t a = src[x * 4u + 3u];
                dst[x * 4u + 0u] = src[x * 4u + 0u] > a ? a : src[x * 4u + 0u];
                dst[x * 4u + 1u] = src[x * 4u + 1u] > a ? a : src[x * 4u + 1u];
                dst[x * 4u + 2u] = src[x * 4u + 2u] > a ? a : src[x * 4u + 2u];
                dst[x * 4u + 3u] = a;
            }
        }
        return;
    }
    float rx = (float)sw / (float)dw;
    float ry = (float)sh / (float)dh;
    for (uint32_t y = 0; y < dh; y++) {
        float sy0 = (float)y * ry;
        float sy1 = fminf((float)(y + 1u) * ry, (float)sh);
        uint32_t iy0 = (uint32_t)floorf(sy0);
        uint32_t iy1 = (uint32_t)ceilf(sy1);
        if (iy1 > sh) iy1 = sh;
        uint8_t *dst = dst_atlas + ((size_t)(ay + y) * UI_COLOR_ATLAS_DIM + ax) * 4u;
        for (uint32_t x = 0; x < dw; x++) {
            float sx0 = (float)x * rx;
            float sx1 = fminf((float)(x + 1u) * rx, (float)sw);
            uint32_t ix0 = (uint32_t)floorf(sx0);
            uint32_t ix1 = (uint32_t)ceilf(sx1);
            if (ix1 > sw) ix1 = sw;
            float acc_b = 0.0f, acc_g = 0.0f, acc_r = 0.0f, acc_a = 0.0f, area = 0.0f;
            for (uint32_t sy = iy0; sy < iy1; sy++) {
                float wy = fminf(sy1, (float)(sy + 1u)) - fmaxf(sy0, (float)sy);
                if (!(wy > 0.0f)) continue;
                size_t srow = (size_t)(bm->pitch >= 0 ? sy : sh - 1u - sy) * stride;
                const uint8_t *src = bm->buffer + srow;
                for (uint32_t sx = ix0; sx < ix1; sx++) {
                    float wx = fminf(sx1, (float)(sx + 1u)) - fmaxf(sx0, (float)sx);
                    if (!(wx > 0.0f)) continue;
                    float wt = wx * wy;
                    const uint8_t *p = src + (size_t)sx * 4u;
                    acc_b += (float)p[0] * wt;
                    acc_g += (float)p[1] * wt;
                    acc_r += (float)p[2] * wt;
                    acc_a += (float)p[3] * wt;
                    area += wt;
                }
            }
            if (!(area > 0.0f)) {
                dst[x * 4u + 0u] = 0u; dst[x * 4u + 1u] = 0u;
                dst[x * 4u + 2u] = 0u; dst[x * 4u + 3u] = 0u;
                continue;
            }
            float inv_a = 1.0f / area;
            uint32_t oa = (uint32_t)lroundf(fminf(fmaxf(acc_a * inv_a, 0.0f), 255.0f));
            uint32_t ob = (uint32_t)lroundf(fminf(fmaxf(acc_b * inv_a, 0.0f), (float)oa));
            uint32_t og = (uint32_t)lroundf(fminf(fmaxf(acc_g * inv_a, 0.0f), (float)oa));
            uint32_t or_ = (uint32_t)lroundf(fminf(fmaxf(acc_r * inv_a, 0.0f), (float)oa));
            dst[x * 4u + 0u] = (uint8_t)ob;
            dst[x * 4u + 1u] = (uint8_t)og;
            dst[x * 4u + 2u] = (uint8_t)or_;
            dst[x * 4u + 3u] = (uint8_t)oa;
        }
    }
}

static bool glyph_map_grow(UiText *t) {
    if (t->glyph_bits >= GLYPH_MAX_BITS) return false;
    uint32_t bits = t->glyph_bits + 1u;
    uint32_t cap = 1u << bits;
    GlyphEntry *next = calloc(cap, sizeof(next[0]));
    if (!next) return false;
    for (uint32_t i = 0; i < t->glyph_cap; i++) {
        const GlyphEntry *old = &t->glyphs[i];
        if (!old->used) continue;
        uint32_t home = (uint32_t)((old->key * 0x9E3779B97F4A7C15uLL) >> (64u - bits));
        for (uint32_t probe = 0; probe < 64u; probe++) {
            uint32_t j = (home + probe) & (cap - 1u);
            if (!next[j].used) { next[j] = *old; break; }
        }
    }
    free(t->glyphs);
    t->glyphs = next;
    t->glyph_cap = cap;
    t->glyph_bits = bits;
    return true;
}

static const GlyphEntry *raster(UiText *t, SizedFont *f, uint32_t gid, uint32_t subbin) {
    // face core and slant 38 bits | glyph 24 | subpixel bin 2.
    uint64_t key = (f->rkey << 26) | ((uint64_t)(gid & 0xFFFFFFu) << 2) | (uint64_t)(subbin & 3u);
    if ((t->glyph_count + 1u) * 2u > t->glyph_cap && !glyph_map_grow(t)) {
        t->atlas_full = true;
        return NULL;
    }
    uint32_t home = (uint32_t)((key * 0x9E3779B97F4A7C15uLL) >> (64u - t->glyph_bits));
    uint32_t ix = t->glyph_cap;
    for (uint32_t probe = 0; probe < 64u; probe++) {
        uint32_t i = (home + probe) & (t->glyph_cap - 1u);
        if (!t->glyphs[i].used) { ix = i; break; }
        if (t->glyphs[i].key == key) return &t->glyphs[i];
    }
    // 64 occupied probes is a saturated map, not a missing glyph: start over.
    if (ix == t->glyph_cap) { t->atlas_full = true; return NULL; }
    GlyphEntry *e = &t->glyphs[ix];
    t->glyphs_used = true;
    t->glyph_count++;

    FT_Vector delta = { (FT_Pos)(subbin * 16u), 0 };
    FT_Matrix lean = { 0x10000, UI_FACE_OBLIQUE_SHEAR, 0, 0x10000 };
    if (!f->color) FT_Set_Transform(f->ft, (f->st && f->st->oblique) ? &lean : NULL, &delta);
    FT_Int32 load_flags = f->color ? (FT_LOAD_COLOR | FT_LOAD_DEFAULT) : f->load;
    FT_Error err = FT_Load_Glyph(f->ft, gid, load_flags);
    if (!err && f->ft->glyph->format != FT_GLYPH_FORMAT_BITMAP) {
        err = FT_Render_Glyph(f->ft->glyph, FT_RENDER_MODE_NORMAL);
    }
    if (!f->color) FT_Set_Transform(f->ft, NULL, NULL);
    const FT_Bitmap *bm = &f->ft->glyph->bitmap;
    uint32_t gw = err ? 0u : bm->width;
    uint32_t gh = err ? 0u : bm->rows;
    size_t stride = bm->pitch >= 0 ? (size_t)bm->pitch : (size_t)(-(ptrdiff_t)bm->pitch);
    FT_Int bl = err ? 0 : f->ft->glyph->bitmap_left;
    FT_Int bt = err ? 0 : f->ft->glyph->bitmap_top;
    if (!err && bm->pixel_mode == FT_PIXEL_MODE_BGRA) {
        float sc = f->k;
        if (gw == 0u || gh == 0u || !bm->buffer || stride < (size_t)gw * 4u ||
            !isfinite(sc) || !(sc > 0.0f)) {
            *e = (GlyphEntry){ .key = key, .used = true };
            return e;
        }
        float fdw = roundf((float)gw * sc);
        float fdh = roundf((float)gh * sc);
        float fbl = roundf((float)bl * sc);
        float fbt = roundf((float)bt * sc);
        uint32_t dw = fdw < 1.0f ? 1u : (fdw > (float)COLOR_GLYPH_MAX_PX ? COLOR_GLYPH_MAX_PX + 1u : (uint32_t)fdw);
        uint32_t dh = fdh < 1.0f ? 1u : (fdh > (float)COLOR_GLYPH_MAX_PX ? COLOR_GLYPH_MAX_PX + 1u : (uint32_t)fdh);
        if (dw > COLOR_GLYPH_MAX_PX || dh > COLOR_GLYPH_MAX_PX ||
            !isfinite(fbl) || !isfinite(fbt) ||
            fbl < (float)INT16_MIN || fbl > (float)INT16_MAX ||
            fbt < (float)INT16_MIN || fbt > (float)INT16_MAX) {
            *e = (GlyphEntry){ .key = key, .used = true };
            return e;
        }
        if (!t->color_atlas) {
            t->color_atlas = calloc((size_t)UI_COLOR_ATLAS_DIM * UI_COLOR_ATLAS_DIM, 4u);
            if (!t->color_atlas) {
                *e = (GlyphEntry){ .key = key, .used = true };
                return e;
            }
        }
        uint32_t cax = t->color_shelf_x, cay = t->color_shelf_y, csh = t->color_shelf_h;
        if (cax + dw + 1u >= UI_COLOR_ATLAS_DIM) {
            cax = 1u;
            cay += csh + 1u;
            csh = 0u;
        }
        if (cay + dh + 1u >= UI_COLOR_ATLAS_DIM) {
            t->atlas_full = true;
            return NULL;
        }
        blit_bgra_scaled(t->color_atlas, cax, cay, dw, dh, bm, stride);
        t->color_shelf_x = cax + dw + 1u;
        t->color_shelf_y = cay;
        t->color_shelf_h = dh > csh ? dh : csh;
        if (cay < t->color_dirty_y0) t->color_dirty_y0 = cay;
        if (cay + dh > t->color_dirty_y1) t->color_dirty_y1 = cay + dh;
        *e = (GlyphEntry){
            .key = key,
            .x = (uint16_t)cax, .y = (uint16_t)cay, .w = (uint16_t)dw, .h = (uint16_t)dh,
            .bx = (int16_t)fbl, .by = (int16_t)fbt,
            .color = true, .used = true,
        };
        return e;
    }
    if (gw == 0 || gh == 0 || gw > GLYPH_MAX_PX || gh > GLYPH_MAX_PX ||
        bl < INT16_MIN || bl > INT16_MAX || bt < INT16_MIN || bt > INT16_MAX ||
        !bm->buffer || stride < gw || bm->pixel_mode != FT_PIXEL_MODE_GRAY) {
        // Nothing to draw (a space, unsupported pixel mode, or larger than the atlas): remember that, so it is not loaded again.
        *e = (GlyphEntry){ .key = key, .used = true };
        return e;
    }
    uint32_t ax = t->shelf_x, ay = t->shelf_y, sh = t->shelf_h;
    if (ax + gw + 1u >= UI_ATLAS_DIM) {
        ax = 1u;
        ay += sh + 1u;
        sh = 0u;
    }
    if (ay + gh + 1u >= UI_ATLAS_DIM) {
        // Never wipe here: glyphs this frame already placed name these texels.
        t->atlas_full = true;
        return NULL;
    }
    for (uint32_t r = 0; r < gh; r++) {
        // A negative pitch is FreeType's bottom-up flow: the buffer holds the last row first, so
        // top row r sits (gh - 1 - r) rows of |pitch| bytes past the buffer, never before it.
        size_t row = (size_t)(bm->pitch >= 0 ? r : gh - 1u - r) * stride;
        memcpy(t->atlas + (size_t)(ay + r) * UI_ATLAS_DIM + ax, bm->buffer + row, gw);
    }
    t->shelf_x = ax + gw + 1u;
    t->shelf_y = ay;
    t->shelf_h = gh > sh ? gh : sh;
    if (ay < t->dirty_y0) t->dirty_y0 = ay;
    if (ay + gh > t->dirty_y1) t->dirty_y1 = ay + gh;
    if (ay + gh > t->atlas_max_y) t->atlas_max_y = ay + gh;
    *e = (GlyphEntry){
        .key = key,
        .x = (uint16_t)ax, .y = (uint16_t)ay, .w = (uint16_t)gw, .h = (uint16_t)gh,
        .bx = (int16_t)bl, .by = (int16_t)bt,
        .used = true,
    };
    return e;
}

// Shapes 'len' bytes into t->shaped; a glyph 'f' lacks comes from the fallback face. Answers the
// glyph count and, through width_px, their whole advance.
typedef struct {
    UiText    *t;
    SizedFont *own;
} PlanFonts;

static bool plan_font(void *ctx, uint32_t book, UiPlanFont *out) {
    PlanFonts *c = (PlanFonts *)ctx;
    SizedFont *f = book == 0u ? c->own : get_font(c->t, UI_FACE_SLOTS + book, c->own->size_milli);
    if (!f) return false;
    out->hb = f->hb;
    out->k = f->k * f->fine;
    out->feats = (book == 0u && f->st) ? f->st->feats : NULL;
    out->nfeat = (book == 0u && f->st) ? f->st->nfeat : 0u;
    // Letter spacing is the run's, whichever face draws a cluster.
    out->track = ui_face_track_px(c->own->st, c->t->scale);
    out->tag = book == 0u ? NULL : f;
    return true;
}

static uint32_t ensure_shaped(UiText *t, uint32_t need);

// The same, by the planner's division of the line into faces and directions (plan_linux.c).
static uint32_t shape_planned(UiText *t, SizedFont *f, const uint8_t *s, uint32_t len, uint32_t base, float *width_px) {
    PlanFonts fonts = { t, f };
    bool rtl = false;
    uint32_t n = ui_plan_shape(t->buf, plan_font, &fonts, f->book, ui_plan_style(f->ft, f->st), s, len, base, t->planned, SHAPE_CAP, width_px, &rtl);
    if (n > 0u) {
        uint32_t cap = ensure_shaped(t, n);
        if (cap < n) n = cap;
    }
    for (uint32_t i = 0; i < n; i++) {
        const UiPlanGlyph *g = &t->planned[i];
        t->shaped[i] = (Shaped){ .gid = g->gid, .cluster = g->cluster, .adv = g->adv, .dx = g->dx, .dy = g->dy, .f = (SizedFont *)g->tag };
    }
    if (n > 0u) {
        t->shaped_rtl = rtl;
        t->shaped_by_plan = true;
    }
    return n;
}

static uint64_t hash_shape_key(uint32_t font_key, uint32_t fb_key, const uint8_t *s, uint32_t len) {
    uint64_t h = 0xcbf29ce484222325uLL;
    uint64_t hdr = ((uint64_t)font_key << 32) | (uint64_t)fb_key;
    for (uint32_t b = 0; b < 8u; b++) {
        h = (h ^ ((hdr >> (b * 8u)) & 0xFFuLL)) * 0x00000100000001b3uLL;
    }
    for (uint32_t b = 0; b < 4u; b++) {
        h = (h ^ (((uint64_t)len >> (b * 8u)) & 0xFFuLL)) * 0x00000100000001b3uLL;
    }
    for (uint32_t i = 0; i < len; i++) {
        h = (h ^ (uint64_t)s[i]) * 0x00000100000001b3uLL;
    }
    h = (h ^ (h >> 30)) * 0xbf58476d1ce4e5b9uLL;
    h = (h ^ (h >> 27)) * 0x94d049bb133111ebuLL;
    return h ^ (h >> 31);
}

// Grows the reusable shaped-glyph scratch buffer to hold at least 'need' glyphs.
// On allocation failure or overflow, keeps the existing buffer and returns its capacity.
static uint32_t ensure_shaped(UiText *t, uint32_t need) {
    if (need <= t->shaped_cap) return need;
    if ((size_t)need > SIZE_MAX / sizeof(Shaped)) return t->shaped_cap;
    uint32_t next = t->shaped_cap ? t->shaped_cap : SHAPE_INIT_CAP;
    while (next < need) {
        if (next > UINT32_MAX / 2u) { next = need; break; }
        next *= 2u;
    }
    if ((size_t)next > SIZE_MAX / sizeof(Shaped)) next = need;
    Shaped *grown = realloc(t->shaped, (size_t)next * sizeof(Shaped));
    if (!grown) return t->shaped_cap;
    t->shaped = grown;
    t->shaped_cap = next;
    return need;
}

// Shapes with a face's features and letter spacing, disabling fixed-width ligatures as
// hb_linux.h does.
static void shape_hb(UiText *t, SizedFont *f, const uint8_t *s, uint32_t len) {
    hb_buffer_clear_contents(t->buf);
    hb_buffer_set_cluster_level(t->buf, HB_BUFFER_CLUSTER_LEVEL_MONOTONE_CHARACTERS);
    // HarfBuzz's UTF-8 entry points take int lengths; a run longer than int can hold is cut there.
    int hb_len = len > 0x7FFFFFFFu ? 0x7FFFFFFF : (int)len;
    hb_buffer_add_utf8(t->buf, (const char *)s, hb_len, 0, hb_len);
    hb_buffer_guess_segment_properties(t->buf);
    hb_feature_t feats[UI_FACE_FEATS + UI_FACE_TRACK_OFF + 2u];
    unsigned nf = 0u;
    if (f->st) {
        for (uint32_t i = 0u; i < f->st->nfeat && i < UI_FACE_FEATS + UI_FACE_TRACK_OFF; i++) feats[nf++] = f->st->feats[i];
    }
    if (f->ft && FT_IS_FIXED_WIDTH(f->ft) && nf + 2u <= UI_FACE_FEATS + UI_FACE_TRACK_OFF + 2u) {
        feats[nf++] = (hb_feature_t){ HB_TAG('l', 'i', 'g', 'a'), 0u, HB_FEATURE_GLOBAL_START, HB_FEATURE_GLOBAL_END };
        feats[nf++] = (hb_feature_t){ HB_TAG('c', 'l', 'i', 'g'), 0u, HB_FEATURE_GLOBAL_START, HB_FEATURE_GLOBAL_END };
    }
    hb_shape(f->hb, t->buf, nf ? feats : NULL, nf);
}

// Shapes 'len' bytes; a glyph 'f' lacks comes from the fallback face. Answers the glyph count
// and, through width_px, their whole advance, and returns the glyphs in *out_glyphs.
static uint32_t shape(UiText *t, SizedFont *f, SizedFont *fb, const uint8_t *s, uint32_t len, float *width_px, const Shaped **out_glyphs) {
    *out_glyphs = t->shaped;
    t->shaped_rtl = false;
    t->shaped_by_plan = false;
    if (!s || len == 0u) {
        *width_px = 0.0f;
        return 0u;
    }
    bool planner = ui_plan_ready();
    if (planner && !ui_plan_plain(s, len)) {
        uint32_t planned = shape_planned(t, f, s, len, 0u, width_px);
        if (planned > 0u) { *out_glyphs = t->shaped; return planned; }
    }
    uint32_t fb_key = fb ? fb->key : 0u;
    bool cacheable = len <= SHAPE_CACHE_MAX_BYTES;
    uint64_t key_hash = 0uLL;
    ShapeEntry *victim = NULL;
    if (cacheable) {
        key_hash = hash_shape_key(f->key, fb_key, s, len);
        ShapeEntry *set = &t->shapes[(key_hash & (SHAPE_CACHE_SETS - 1u)) * SHAPE_CACHE_WAYS];
        for (uint32_t way = 0; way < SHAPE_CACHE_WAYS; way++) {
            if (set[way].used && set[way].hash == key_hash && set[way].font_key == f->key &&
                set[way].fb_key == fb_key && set[way].byte_len == len &&
                memcmp(shape_entry_bytes(&set[way]), s, (size_t)len) == 0) {
                set[way].last_use = ++t->clock;
                *width_px = set[way].width_px;
                *out_glyphs = set[way].glyph_count > 0u ? shape_entry_glyphs(&set[way]) : t->shaped;
                return set[way].glyph_count;
            }
            if (!set[way].used) {
                if (!victim || victim->used) victim = &set[way];
            } else if (!victim || (victim->used && set[way].last_use < victim->last_use)) {
                victim = &set[way];
            }
        }
    }
    shape_hb(t, f, s, len);
    unsigned int count = 0;
    const hb_glyph_info_t *info = hb_buffer_get_glyph_infos(t->buf, &count);
    const hb_glyph_position_t *pos = hb_buffer_get_glyph_positions(t->buf, &count);
    if (planner) {
        // A plain run that lacks a glyph after all (a symbol its face doesn't have) is planned.
        bool lacks = false;
        for (uint32_t i = 0; i < (uint32_t)count && !lacks; i++) lacks = info[i].codepoint == 0u;
        uint32_t planned = lacks ? shape_planned(t, f, s, len, 0u, width_px) : 0u;
        if (planned > 0u) { *out_glyphs = t->shaped; return planned; }
        if (lacks) {
            // The planner had nothing: shape again, since asking it reused the buffer.
            shape_hb(t, f, s, len);
            info = hb_buffer_get_glyph_infos(t->buf, &count);
            pos = hb_buffer_get_glyph_positions(t->buf, &count);
        }
    }
    bool has_emoji = t->emoji.set && t->emoji_buf != NULL;
    uint32_t failed_emoji_start = 0u;
    uint32_t failed_emoji_end = 0u;
    bool truncated = false;
    uint32_t n = 0u;
    float w = 0.0f;
    for (uint32_t i = 0; i < (uint32_t)count; ) {
        Shaped g = {
            .gid = info[i].codepoint, .cluster = info[i].cluster,
            .adv = (float)pos[i].x_advance / 64.0f * f->fine * f->k,
            .dx = (float)pos[i].x_offset / 64.0f * f->fine * f->k,
            .dy = (float)pos[i].y_offset / 64.0f * f->fine * f->k,
            .f = NULL,
        };
        uint8_t ch = g.cluster < len ? s[g.cluster] : 0u;
        if (ch == '\t' || ch == '\r' || ch == '\n') {
            // Render tabs as a single blank space and suppress CR/LF so they never draw .notdef.
            float adv = 0.0f;
            if (ch == '\t') {
                hb_font_t *shb = f->hb;
                float fine = f->fine * f->k;
                hb_codepoint_t sg = 0;
                if (!hb_font_get_nominal_glyph(shb, ' ', &sg)) {
                    if (!fb) {
                        fb = get_font(t, FALLBACK_SLOT, f->size_milli);
                        if (fb == f) fb = NULL;
                    }
                    if (fb) {
                        shb = fb->hb;
                        fine = fb->fine * fb->k;
                        if (!hb_font_get_nominal_glyph(shb, ' ', &sg)) sg = 0;
                    }
                }
                if (sg != 0) adv = (float)hb_font_get_glyph_h_advance(shb, sg) / 64.0f * fine;
            }
            g = (Shaped){ .cluster = g.cluster, .adv = adv, .blank = true };
        } else {
            if (has_emoji && !(g.cluster >= failed_emoji_start && g.cluster < failed_emoji_end)) {
                uint32_t b0 = g.cluster;
                uint32_t b1 = ui_emoji_span_end(s, len, b0, g.gid == 0u);
                uint32_t next_off = ui_utf8_next_off(s, len, b0);
                bool ltr_ok = i == 0u || info[i - 1u].cluster <= b0;
                if (b1 > b0 && (b1 == next_off || ltr_ok)) {
                    SizedFont *ef = get_emoji_font(t, f, fb);
                    if (ef) {
                        ui_hb_shape_utf8(ef->hb, ef->ft, t->emoji_buf, s + b0, b1 - b0);
                        unsigned int en = 0;
                        const hb_glyph_info_t *ei = hb_buffer_get_glyph_infos(t->emoji_buf, &en);
                        const hb_glyph_position_t *ep = hb_buffer_get_glyph_positions(t->emoji_buf, &en);
                        uint32_t fail_end = ui_emoji_shape_fail_end(ei, en, s + b0, b1 - b0);
                        if (fail_end == 0u) {
                            for (unsigned int k = 0; k < en; k++) {
                                if (n == UINT32_MAX || ensure_shaped(t, n + 1u) <= n) {
                                    truncated = true;
                                    break;
                                }
                                Shaped eg = { .cluster = b0 + ei[k].cluster };
                                if (ei[k].codepoint == 0u) {
                                    eg.blank = true;
                                } else {
                                    eg.gid = ei[k].codepoint;
                                    eg.adv = (float)ep[k].x_advance / 64.0f * ef->fine * ef->k;
                                    eg.dx = (float)ep[k].x_offset / 64.0f * ef->fine * ef->k;
                                    eg.dy = (float)ep[k].y_offset / 64.0f * ef->fine * ef->k;
                                    eg.f = ef;
                                }
                                t->shaped[n++] = eg;
                                w += eg.adv;
                            }
                            if (truncated) break;
                            i++;
                            while (i < (uint32_t)count && info[i].cluster >= b0 && info[i].cluster < b1) i++;
                            continue;
                        }
                        failed_emoji_start = b0;
                        failed_emoji_end = b0 + fail_end;
                    }
                }
            }
            if (g.gid == 0u) {
                uint32_t cp = ui_utf8_scalar_at(s, len, g.cluster);
                if (ui_is_emoji_ignorable(cp)) {
                    g = (Shaped){ .cluster = g.cluster, .adv = 0.0f, .blank = true };
                } else {
                    if (!fb) {
                        fb = get_font(t, FALLBACK_SLOT, f->size_milli);
                        if (fb == f) fb = NULL;
                    }
                    if (fb) {
                        FT_UInt fg = FT_Get_Char_Index(fb->ft, cp);
                        if (fg && FT_Load_Glyph(fb->ft, fg, FT_LOAD_NO_HINTING) == 0) {
                            g = (Shaped){ .gid = fg, .cluster = g.cluster, .adv = (float)fb->ft->glyph->advance.x / 64.0f * fb->k, .f = fb };
                        }
                    }
                }
            }
        }
        if (n == UINT32_MAX || ensure_shaped(t, n + 1u) <= n) {
            truncated = true;
            break;
        }
        t->shaped[n++] = g;
        w += g.adv;
        i++;
    }
    // Letter spacing: so much after every cluster, the last one too.
    float track = ui_face_track_px(f->st, t->scale);
    for (uint32_t i = 0; track != 0.0f && i < n; i++) {
        if (i + 1u == n || t->shaped[i + 1u].cluster != t->shaped[i].cluster) {
            t->shaped[i].adv += track;
            w += track;
        }
    }
    *width_px = w;
    if (cacheable && victim && !truncated && n <= SHAPE_CACHE_MAX_GLYPHS) {
        size_t glyph_bytes = (size_t)n * sizeof(Shaped);
        size_t total = glyph_bytes + (size_t)len;
        void *raw = malloc(total);
        if (raw) {
            if (n > 0u) memcpy(raw, t->shaped, glyph_bytes);
            memcpy((uint8_t *)raw + glyph_bytes, s, (size_t)len);
            free(victim->buf);
            *victim = (ShapeEntry){
                .hash = key_hash, .last_use = ++t->clock,
                .font_key = f->key, .fb_key = fb_key,
                .byte_len = len, .glyph_count = n, .width_px = w,
                .buf = raw, .used = true,
            };
            *out_glyphs = n > 0u ? shape_entry_glyphs(victim) : t->shaped;
            return n;
        }
    }
    *out_glyphs = t->shaped;
    return n;
}

typedef struct {
    blood_f16x4 color;
    uint32_t    clip_ix;
    GlyphInst  *out;
    uint32_t    n;
    uint32_t    cap;
    // The run's TextRun.shift in pixels and its TextRun.loose: zero for a run at rest.
    float       shift_x, shift_y, loose, zoom, zoom_y;
    // Per-run baseline-snap range (snap_min_px <= 0 <= snap_max_px) and emitted quad Y bounds (px).
    float       snap_min_px, snap_max_px, glyph_y0_px, glyph_y1_px;
} Emit;

static void emit_glyph(UiText *t, Emit *em, SizedFont *f, uint32_t gid, float gx, float base_px, float dy) {
    if (em->n >= em->cap || !isfinite(gx) || !isfinite(base_px) || !isfinite(dy)) return;
    bool single_bin = f->color || (f->key & 0xFFFFu) > GLYPH_SINGLE_BIN_PX * 4u;
    float fl = 0.0f;
    uint32_t subbin = 0u;
    if (single_bin) {
        fl = roundf(gx);
    } else {
        // The nearest quarter pixel, a half going up, as Skia places a glyph and Rune with it. Pens
        // are first put on 256ths of a pixel, so the noise of advances summed in floats can't tip one
        // that sits on a step.
        float quarters = floorf((roundf(gx * 256.0f) / 256.0f + 0.125f) * 4.0f);
        fl = floorf(quarters * 0.25f);
        subbin = (uint32_t)(quarters - fl * 4.0f) & 3u;
        // A face on whole pens takes the nearer whole pixel of that quarter, a half going up.
        if (f->whole) {
            if (subbin >= 2u) fl += 1.0f;
            subbin = 0u;
        }
    }
    const GlyphEntry *e = raster(t, f, gid, subbin);
    if (!e || e->w == 0 || e->h == 0) return;
    float inv = 1.0f / (float)(e->color ? UI_COLOR_ATLAS_DIM : UI_ATLAS_DIM);
    GlyphInst *g = &em->out[em->n++];
    // At rest a glyph is the raster of its quarter-pixel bin on a whole pixel, and its baseline is
    // on a whole pixel. A run in motion is that same raster moved by its shift, between pixels
    // (glyph_fs), plus the share of the rest's rounding it has let go of.
    float raw_y = base_px - dy;
    float snap_y = roundf(raw_y);
    g->pos = (blood_f32x2){ fl + (float)e->bx, snap_y - (float)e->by };
    if (em->shift_x != 0.0f || em->shift_y != 0.0f || em->loose != 0.0f) {
        g->pos = (blood_f32x2){
            g->pos[0] + em->shift_x + em->loose * (gx - fl - 0.25f * (float)subbin),
            g->pos[1] + em->shift_y + em->loose * (raw_y - snap_y),
        };
    }
    if (em->zoom != 1.0f || em->zoom_y != 1.0f) {
        g->pos = (blood_f32x2){ g->pos[0] * em->zoom, g->pos[1] * em->zoom_y };
    }
    // Negative color.a marks a BGRA8 color-atlas glyph carrying opacity -color.a (matching
    // color_glyph_fs in shaders.wgsl.inc); tr->rgba[3] == 0 runs are already skipped.
    g->color = e->color
        ? (blood_f16x4){ (_Float16)0.0f, (_Float16)0.0f, (_Float16)0.0f, (_Float16)(-(float)em->color[3]) }
        : em->color;
    g->size = (blood_f16x2){ (_Float16)(e->w * em->zoom), (_Float16)(e->h * em->zoom_y) };
    if (em->loose < 1.0f && isfinite(raw_y) && isfinite(g->pos[1])) {
        float snap_off = (1.0f - em->loose) * (snap_y - raw_y) * em->zoom_y;
        if (snap_off < em->snap_min_px) em->snap_min_px = snap_off;
        if (snap_off > em->snap_max_px) em->snap_max_px = snap_off;
        float gy0 = floorf(g->pos[1]);
        float gy1 = gy0 + (float)g->size[1] + ceilf(g->pos[1] - gy0);
        if (isfinite(gy0) && gy0 < em->glyph_y0_px) em->glyph_y0_px = gy0;
        if (isfinite(gy1) && gy1 > em->glyph_y1_px) em->glyph_y1_px = gy1;
    }
    g->uv_pos = (blood_f16x2){ (_Float16)((float)e->x * inv), (_Float16)((float)e->y * inv) };
    g->uv_size = (blood_f16x2){ (_Float16)((float)e->w * inv), (_Float16)((float)e->h * inv) };
    g->clip_ix = em->clip_ix;
}

// Where the baseline of one line falls in a box `h_px` high whose top is at `top_px`: the face's
// ascent and descent each rounded to a whole pixel, and the room left over halved with the half
// above rounded down. It is CSS's rule for a line box and Rune's (Parley's, quantising), so a
// line of text sits on the same row of pixels in both. Centring the unrounded pair and rounding
// once, as this did, put about every other line a pixel lower. A glyph borrowed from another
// face sits on the same baseline: the run's own face says where the line is.
static float line_base(const SizedFont *f, float top_px, float h_px) {
    float a = roundf(f->ascent_fine), d = roundf(f->descent_fine);
    return top_px + a + floorf((h_px - a - d) * 0.5f);
}

// Shaped glyphs [i0, i1) from pen x_px on the baseline base_px.
static void emit_range(UiText *t, Emit *em, SizedFont *f, const Shaped *glyphs, uint32_t i0, uint32_t i1, float x_px, float base_px) {
    float pen = x_px;
    for (uint32_t i = i0; i < i1; i++) {
        const Shaped *g = &glyphs[i];
        if (!g->blank) emit_glyph(t, em, g->f ? g->f : f, g->gid, pen + g->dx, base_px, g->dy);
        pen += g->adv;
    }
}

static void emit_line(UiText *t, Emit *em, SizedFont *f, SizedFont *fb, const uint8_t *s, uint32_t len, const TextRun *tr) {
    float sc = t->scale;
    float box_x = tr->rect[0] * sc, box_w = tr->rect[2] * sc;
    float tw = 0.0f;
    const Shaped *glyphs = t->shaped;
    uint32_t n = shape(t, f, fb, s, len, &tw, &glyphs);
    bool rtl = t->shaped_rtl;
    uint32_t first = 0, keep = n;
    uint32_t ell = 0;
    float ell_adv = 0.0f;
    if (tw > (tr->rect[2] + 1.0f) * sc && tr->rect[2] > 20.0f) {
        // Too wide: as many glyphs as fit beside an ellipsis, then the ellipsis. A line that
        // reads right to left ends at its left, so that is the end it loses.
        ell = FT_Get_Char_Index(f->ft, 0x2026u);
        if (ell && FT_Load_Glyph(f->ft, ell, FT_LOAD_NO_HINTING) == 0) ell_adv = (float)f->ft->glyph->advance.x / 64.0f;
        float w = 0.0f;
        // No space before the ellipsis: "deliveries…", not "deliveries …".
        if (rtl) {
            first = n;
            while (first > 0 && w + glyphs[first - 1u].adv <= box_w - ell_adv) w += glyphs[--first].adv;
            while (first < n && glyphs[first].cluster < len && s[glyphs[first].cluster] == ' ') w -= glyphs[first++].adv;
        } else {
            keep = 0;
            while (keep < n && w + glyphs[keep].adv <= box_w - ell_adv) w += glyphs[keep++].adv;
            while (keep > 0 && glyphs[keep - 1u].cluster < len && s[glyphs[keep - 1u].cluster] == ' ') w -= glyphs[--keep].adv;
        }
        tw = w + ell_adv;
    }
    float ox = box_x;
    uint8_t al = tr->align & 0x03u;
    if (al == 1 && tw < box_w) ox += (box_w - tw) * 0.5f;
    else if (al == 2 && tw < box_w) ox += box_w - tw;
    bool untrimmed = false;
    float pitch_pt = ui_run_line_pitch(tr, &untrimmed);
    float nat_px = 0.0f, nat_base = 0.0f;
    if (untrimmed) ui_norm_line_metrics(f->ascent_px, f->descent_px, f->line_px, &nat_px, &nat_base);
    float base;
    if ((tr->align & UI_RUN_TRIM_CAP) != 0u && f->cap_px > 0.0f) {
        base = tr->rect[1] * sc + (tr->rect[3] * sc + f->cap_px) * 0.5f;
    } else if (untrimmed && nat_px > 0.0f && isfinite(nat_px)) {
        float pitch_px = pitch_pt * sc;
        float line_y = tr->rect[1] * sc + (tr->rect[3] * sc - pitch_px) * 0.5f
            + ui_line_inset(pitch_px, nat_px, nat_base);
        base = line_y + nat_base;
    } else {
        base = line_base(f, tr->rect[1] * sc, tr->rect[3] * sc);
    }
    bool cut = first > 0 || keep < n;
    emit_range(t, em, f, glyphs, first, keep, (cut && rtl) ? ox + ell_adv : ox, base);
    if (cut && ell) {

        float pen = ox;
        if (!rtl) for (uint32_t i = 0; i < keep; i++) pen += glyphs[i].adv;
        emit_glyph(t, em, f, ell, pen, base, 0.0f);
    }
}

// One line of a wrapped paragraph that a plan shapes: its bytes shaped by themselves in the
// paragraph's direction.
static void emit_planned_line(UiText *t, Emit *em, SizedFont *f, const uint8_t *s, uint32_t len, uint32_t base, float box_x, float base_px) {
    float w = 0.0f;
    uint32_t n = len > 0u ? shape_planned(t, f, s, len, base, &w) : 0u;
    emit_range(t, em, f, t->shaped, 0, n, box_x, base_px);
}

// A paragraph a plan shapes, wrapped greedily at its spaces: each word measured as the planner
// shapes it, and each line then shaped whole, so its parts sit in the order they are read in.
// False when the box ran out of room.
static bool emit_planned_paragraph(
    UiText *t, Emit *em, SizedFont *f, const uint8_t *s, uint32_t len, uint32_t base,
    float box_x, float box_w, float bottom, float pitch, float *base_px, uint32_t *lines,
    bool explicit_pitch, double rel_bottom, bool untrimmed, float base0, float nat_px
) {
    float space = 0.0f;
    (void)shape_planned(t, f, (const uint8_t *)" ", 1u, 1u, &space);
    uint32_t line0 = 0, at = 0, end = 0;
    float w = 0.0f;
    bool any = false;
    while (at <= len) {
        uint32_t stop = at;
        while (stop < len && s[stop] != ' ') stop++;
        float ww = 0.0f;
        if (stop > at) (void)shape_planned(t, f, s + at, stop - at, base, &ww);
        if (any && w + space + ww > box_w) {
            if (*lines >= MAX_LINES || *lines == UINT32_MAX) return false;
            if (explicit_pitch) {
                double rel_end = untrimmed
                    ? ((double)*lines + 1.0) * (double)pitch
                    : (double)*lines * (double)pitch + (double)nat_px;
                if (!(rel_end <= rel_bottom)) return false;
                *base_px = base0 + (float)*lines * pitch;
            } else if (*base_px + f->descent_px > bottom + 0.5f) {
                return false;
            }
            if (em) emit_planned_line(t, em, f, s + line0, end - line0, base, box_x, *base_px);
            (*lines)++;
            if (!explicit_pitch) *base_px += pitch;
            line0 = at;
            w = ww;
        } else {
            w += (any ? space : 0.0f) + ww;
        }
        any = true;
        end = stop;
        if (stop >= len) break;
        at = stop + 1u;
    }
    if (*lines >= MAX_LINES || *lines == UINT32_MAX) return false;
    if (explicit_pitch) {
        double rel_end = untrimmed
            ? ((double)*lines + 1.0) * (double)pitch
            : (double)*lines * (double)pitch + (double)nat_px;
        if (!(rel_end <= rel_bottom)) return false;
        *base_px = base0 + (float)*lines * pitch;
    } else if (*base_px + f->descent_px > bottom + 0.5f) {
        return false;
    }
    if (em) emit_planned_line(t, em, f, s + line0, end - line0, base, box_x, *base_px);
    (*lines)++;
    if (!explicit_pitch) *base_px += pitch;
    return true;
}

// A run taller than 2.2 lines: each paragraph wrapped greedily at its spaces.
// Returns the number of lines visited; when em is NULL, counts lines without rasterizing.
static uint32_t emit_wrapped(UiText *t, Emit *em, SizedFont *f, SizedFont *fb, const uint8_t *s, uint32_t len, const TextRun *tr) {
    float sc = t->scale;
    float box_x = tr->rect[0] * sc, box_w = tr->rect[2] * sc;
    float top = tr->rect[1] * sc;
    float bottom = (tr->rect[1] + tr->rect[3]) * sc;
    double rel_bottom = (double)tr->rect[3] * (double)sc + 0.5;
    bool untrimmed = false;
    float pitch_pt = ui_run_line_pitch(tr, &untrimmed);
    bool explicit_pitch = pitch_pt > 0.0f;
    float pitch = explicit_pitch ? pitch_pt * sc : f->line_px;
    float nat_px = 0.0f, nat_base = 0.0f;
    ui_norm_line_metrics(f->ascent_px, f->descent_px, f->line_px, &nat_px, &nat_base);
    float inset = untrimmed ? ui_line_inset(pitch, nat_px, nat_base) : 0.0f;
    float base0 = explicit_pitch
        ? (top + inset + nat_base)
        : (tr->rect[1] * sc + pitch - f->descent_px);
    float base = base0;
    uint32_t line_idx = 0u;
    uint32_t p0 = 0;
    while (p0 <= len) {
        if (line_idx == UINT32_MAX || line_idx >= MAX_LINES || (em && em->n >= em->cap)) return line_idx;
        uint32_t p1 = p0;
        while (p1 < len && s[p1] != '\n' && s[p1] != '\r') p1++;
        float pw = 0.0f;
        const Shaped *glyphs = NULL;
        uint32_t n = p1 > p0 ? shape(t, f, fb, s + p0, p1 - p0, &pw, &glyphs) : 0;
        if (n > 0u && t->shaped_by_plan) {
            if (!emit_planned_paragraph(t, em, f, s + p0, p1 - p0, t->shaped_rtl ? 2u : 1u,
                    box_x, box_w, bottom, pitch, &base, &line_idx,
                    explicit_pitch, rel_bottom, untrimmed, base0, nat_px)) return line_idx;
            if (p1 >= len) break;
            p0 = p1 + ((s[p1] == '\r' && p1 + 1u < len && s[p1 + 1u] == '\n') ? 2u : 1u);
            continue;
        }
        uint32_t start = 0;
        do {
            if (line_idx == UINT32_MAX || line_idx >= MAX_LINES || (em && em->n >= em->cap)) return line_idx;
            if (explicit_pitch) {
                double rel_end = untrimmed
                    ? ((double)line_idx + 1.0) * (double)pitch
                    : (double)line_idx * (double)pitch + (double)nat_px;
                if (!(rel_end <= rel_bottom)) return line_idx;
                base = base0 + (float)line_idx * pitch;
            } else if (base + f->descent_px > bottom + 0.5f) {
                return line_idx;
            }
            float w = 0.0f;
            uint32_t i = start, brk = UINT32_MAX;
            while (i < n) {
                float a = glyphs[i].adv;
                bool space = s[p0 + glyphs[i].cluster] == ' ';
                if (w + a > box_w && i > start) {
                    // HostText.wrap consumes the first space if none in this run fit.
                    if (space && brk != i - 1u) brk = i;
                    break;
                }
                if (space) brk = i;
                w += a;
                i++;
            }
            uint32_t end = i, next = i;
            if (i < n && brk != UINT32_MAX && brk > start) { end = brk; next = brk + 1; }
            if (em) {
                float ox = box_x;
                uint8_t al = tr->align & 0x03u;
                if (al == 1u || al == 2u) {
                    uint32_t trim_start = start, trim_end = end;
                    float lead_w = 0.0f;
                    // HarfBuzz emits monotone descending clusters for RTL paragraphs, placing
                    // logically trailing spaces at the visual start of the line.
                    if (end - start > 1u && glyphs[start].cluster > glyphs[end - 1u].cluster) {
                        while (trim_start < end && s[p0 + glyphs[trim_start].cluster] == ' ') {
                            lead_w += glyphs[trim_start].adv;
                            trim_start++;
                        }
                    } else {
                        while (trim_end > start && s[p0 + glyphs[trim_end - 1u].cluster] == ' ') {
                            trim_end--;
                        }
                    }
                    float lw = 0.0f;
                    for (uint32_t k = trim_start; k < trim_end; k++) lw += glyphs[k].adv;
                    ox += ui_align_offset(al, box_w, lw);
                    if (trim_start < end && isfinite(lead_w)) ox -= lead_w;
                }
                emit_range(t, em, f, glyphs, start, end, ox, base);
            }

            if (!explicit_pitch) base += pitch;
            line_idx++;
            start = next;
        } while (start < n);
        if (p1 >= len) break;
        p0 = p1 + ((s[p1] == '\r' && p1 + 1u < len && s[p1 + 1u] == '\n') ? 2u : 1u);
    }
    return line_idx;
}

uint32_t ui_text_shape(
    UiText *t,
    const TextRun *runs, uint32_t run_count,
    const uint8_t *text_bytes, uint64_t text_len,
    bool overlay,
    GlyphInst *out, uint32_t start, uint32_t cap,
    ClipRect *clips, uint32_t *clip_count, uint32_t clip_cap, uint32_t frame_clips
) {
    return ui_text_shape_band(t, runs, run_count, text_bytes, text_len, overlay,
        out, start, cap, clips, clip_count, clip_cap, frame_clips, -1);
}

uint32_t ui_text_shape_band(
    UiText *t,
    const TextRun *runs, uint32_t run_count,
    const uint8_t *text_bytes, uint64_t text_len,
    bool overlay,
    GlyphInst *out, uint32_t start, uint32_t cap,
    ClipRect *clips, uint32_t *clip_count, uint32_t clip_cap, uint32_t frame_clips,
    int32_t want_band
) {
    if (!t || !runs || !text_bytes || !out || want_band > (int32_t)UI_MAX_DRAW_BAND) return 0;
    Emit em = { .out = out, .n = start, .cap = cap };
    for (uint32_t i = 0; i < run_count; i++) {
        const TextRun *tr = &runs[i];
        if (((tr->align & UI_RUN_OVERLAY) != 0) != overlay) continue;
        if (want_band >= 0 && ui_run_band(tr) != (uint32_t)want_band) continue;
        // size_milli == 0 encodes a non-positive/NaN/Inf point size: draw zero pixels.
        if (tr->size_milli == 0u) continue;
        if (tr->byte_len == 0 || (uint64_t)tr->byte_off + (uint64_t)tr->byte_len > text_len) continue;
        if (!isfinite(tr->rect[0]) || !isfinite(tr->rect[1]) || !isfinite(tr->rect[2]) || !isfinite(tr->rect[3])) continue;
        if (!(tr->rect[2] > 1.0f) || !(tr->rect[3] > 1.0f) || tr->rgba[3] == 0) continue;

        // A run in motion is drawn TextRun.shift points from its rect.
        float shift_x = isfinite(tr->shift[0]) ? tr->shift[0] : 0.0f;
        float shift_y = isfinite(tr->shift[1]) ? tr->shift[1] : 0.0f;
        em.shift_x = shift_x * t->scale;
        em.shift_y = shift_y * t->scale;
        em.loose = isfinite(tr->loose) ? fminf(fmaxf(tr->loose, 0.0f), 1.0f) : 0.0f;

        bool clip_indexed = (tr->align & UI_RUN_CLIP_INDEX) != 0u;
        float zoom = clip_indexed && isfinite(tr->clip[2]) && tr->clip[2] > 0 ? tr->clip[2] : 1.0f;
        bool banded = (tr->align & (UI_RUN_BANDED | UI_RUN_CLIP_INDEX)) == (UI_RUN_BANDED | UI_RUN_CLIP_INDEX);
        ClipRect ref_clip = { { 0.0f, 0.0f, 0.0f, 0.0f }, { 0.0f, 0.0f, 0.0f, 0.0f } };
        bool has_ref = false;
        bool has_clip = false;
        float parent_y = 0.0f, parent_h = 0.0f;
        bool trim_cap = (tr->align & UI_RUN_TRIM_CAP) != 0u;
        bool untrimmed = false;
        float pitch_pt = ui_run_line_pitch(tr, &untrimmed);
        // Untrimmed pitched runs can shift outside tr->rect (including zero-cap_px fonts with
        // UI_RUN_TRIM_CAP), so defer vertical culling until font metrics are loaded.
        bool defer_vclip = untrimmed && pitch_pt > 0.0f;
        // Glyphs are clipped to the run's rect, where it is drawn, cut by its clip when it has one.
        float box_y = tr->rect[1] + shift_y, box_h = tr->rect[3];
        float cx = tr->rect[0] + shift_x, cy = box_y, cw = tr->rect[2], ch = box_h;
        // A slanted face leans its last glyph past the advance the rect was measured from.
        const UiFaceStyle *lean_st = ui_text_face_style(t, tr->face);
        if (lean_st && lean_st->oblique) cw += (float)tr->size_milli / 64.0f * 0.22f;
        cw *= zoom;
        ch *= zoom;
        if (clip_indexed) {
            uint32_t ref_ix = 0u;
            memcpy(&ref_ix, &tr->clip, sizeof(ref_ix));
            if (!(banded && ref_ix == UI_NO_CLIP)) {
                if (!clips || ref_ix >= frame_clips || ref_ix >= clip_cap) continue;
                ref_clip = clips[ref_ix];
                if (!isfinite(ref_clip.rect[0]) || !isfinite(ref_clip.rect[1]) ||
                    !isfinite(ref_clip.rect[2]) || !isfinite(ref_clip.rect[3])) continue;
                if (ref_clip.rect[0] != 0.0f || ref_clip.rect[1] != 0.0f || ref_clip.rect[2] != 0.0f || ref_clip.rect[3] != 0.0f) {
                    float x0 = fmaxf(cx, ref_clip.rect[0]), y0 = fmaxf(cy, ref_clip.rect[1]);
                    float x1 = fminf(cx + cw, ref_clip.rect[0] + ref_clip.rect[2]), y1 = fminf(cy + ch, ref_clip.rect[1] + ref_clip.rect[3]);
                    cx = x0; cy = y0; cw = fmaxf(0.0f, x1 - x0); ch = fmaxf(0.0f, y1 - y0);
                    has_ref = true;
                    has_clip = true;
                    parent_y = ref_clip.rect[1];
                    parent_h = ref_clip.rect[3];
                }
            }
        } else if (tr->clip[0] != 0.0f || tr->clip[1] != 0.0f || tr->clip[2] != 0.0f || tr->clip[3] != 0.0f) {
            if (!isfinite(tr->clip[0]) || !isfinite(tr->clip[1]) ||
                !isfinite(tr->clip[2]) || !isfinite(tr->clip[3])) continue;
            float x0 = fmaxf(cx, tr->clip[0]), y0 = fmaxf(cy, tr->clip[1]);
            float x1 = fminf(cx + cw, tr->clip[0] + tr->clip[2]), y1 = fminf(cy + ch, tr->clip[1] + tr->clip[3]);
            cx = x0; cy = y0; cw = fmaxf(0.0f, x1 - x0); ch = fmaxf(0.0f, y1 - y0);
            has_clip = true;
            parent_y = tr->clip[1];
            parent_h = tr->clip[3];
        }
        if (!isfinite(cx) || !isfinite(cy) || !isfinite(box_y) || !(cw > 0.5f) ||
            (!defer_vclip && !(ch > 0.5f)) || (has_clip && !(parent_h > 0.5f))) continue;
        // Every text run requires a clip slot; fail closed (drop) when the clip table is full.
        if (!clips || !clip_count || *clip_count >= clip_cap) continue;
        if (defer_vclip && em.n >= em.cap) continue;
        // A system face is never set under 4 points; a slot the app registered is, down to
        // UI_FACE_MIN_PT, and what stands in for its missing glyphs with it.
        uint16_t run_sm = (tr->face < UI_FACE_USER && tr->size_milli < UI_FACE_SYSTEM_MIN_MILLI) ? UI_FACE_SYSTEM_MIN_MILLI : tr->size_milli;
        SizedFont *fb = NULL;
        SizedFont *f = get_font(t, tr->face, run_sm);
        if (!f) continue;
        const uint8_t *s = text_bytes + tr->byte_off;
        em.zoom = ui_run_scale(tr);
        em.zoom_y = ui_run_scale_y(tr, em.zoom);
        TextRun natural;
        if (em.zoom != 1.0f || em.zoom_y != 1.0f) {
            natural = ui_natural_run_xy(tr, em.zoom, em.zoom_y);
            tr = &natural;
            em.loose = 1.0f;
            em.shift_x /= em.zoom;
            em.shift_y /= em.zoom_y;
        }
        float size_pt = (float)tr->size_milli / 64.0f;
        bool wrapped = !trim_cap && tr->rect[3] > size_pt * 2.2f;
        bool has_fade_y = ui_run_has_fade_y(tr, clip_indexed, has_ref, ref_clip);
        UiVclipPlan vp = {
            .defer = defer_vclip, .has_ref = has_ref, .has_clip = has_clip,
            .has_fade_y = has_fade_y, .sc = t->scale, .box_y = box_y, .box_h = box_h,
            .cx = cx, .cy = cy, .cw = cw, .ch = ch, .zoom_y = em.zoom_y, .shift_y = shift_y,
            .parent_y = parent_y, .parent_h = parent_h, .ref_clip = ref_clip,
        };
        if (defer_vclip) {
            UiVclipStatus st = ui_vclip_plan(&vp, tr, wrapped, trim_cap, pitch_pt,
                f->ascent_px, f->descent_px, f->line_px, f->cap_px);
            if (st == UI_VCLIP_DROP) continue;
            if (st == UI_VCLIP_COUNT && !ui_vclip_apply_count(
                    &vp, emit_wrapped(t, NULL, f, fb, s, tr->byte_len, tr))) continue;
        }
        ClipRect want_clip;
        if (!ui_vclip_make_clip(&vp, &want_clip)) continue;
        uint32_t slot = *clip_count;
        uint32_t clip_ix = slot;
        if (has_fade_y) {
            uint32_t feather = (uint32_t)lrintf(fminf(255.0f, tr->fade_y) * 64.0f) & 0x3FFFu;
            clip_ix |= feather << 16;
        }
        uint32_t pol = (tr->align & UI_RUN_ON_LIGHT) ? 1u : ((tr->align & UI_RUN_ON_DARK) ? 2u : 0u);
        em.clip_ix = clip_ix | (pol << 30);
        float a = (float)tr->rgba[3] / 255.0f;
        em.color = (blood_f16x4){
            (_Float16)(srgb_to_lin(tr->rgba[0]) * a), (_Float16)(srgb_to_lin(tr->rgba[1]) * a),
            (_Float16)(srgb_to_lin(tr->rgba[2]) * a), (_Float16)a,
        };
        em.snap_min_px = 0.0f;
        em.snap_max_px = 0.0f;
        em.glyph_y0_px = INFINITY;
        em.glyph_y1_px = -INFINITY;
        uint32_t g_start = em.n;
        uint32_t drawn = 0u;
        if (wrapped) drawn = emit_wrapped(t, &em, f, fb, s, tr->byte_len, tr);
        else emit_line(t, &em, f, fb, s, tr->byte_len, tr);
        if (!ui_vclip_finish(&vp, em.n != g_start, drawn, &want_clip)) {
            em.n = g_start;
            continue;
        }
        if (em.n > g_start) {
            ui_vclip_cover_snap(&vp, em.snap_min_px, em.snap_max_px,
                                em.glyph_y0_px, em.glyph_y1_px, &want_clip);
        }
        clips[slot] = want_clip;
        (*clip_count)++;
    }
    return em.n - start;
}

bool ui_text_take_dirty(UiText *t, uint32_t *y0, uint32_t *y1) {
    if (!t || t->dirty_y1 <= t->dirty_y0) return false;
    *y0 = t->dirty_y0;
    *y1 = t->dirty_y1 > UI_ATLAS_DIM ? UI_ATLAS_DIM : t->dirty_y1;
    t->dirty_y0 = UI_ATLAS_DIM;
    t->dirty_y1 = 0;
    return true;
}

const uint8_t *ui_text_atlas(const UiText *t) {
    return t ? t->atlas : NULL;
}

bool ui_text_take_color_dirty(UiText *t, uint32_t *y0, uint32_t *y1) {
    if (!t || !t->color_atlas || t->color_dirty_y1 <= t->color_dirty_y0) return false;
    *y0 = t->color_dirty_y0;
    *y1 = t->color_dirty_y1 > UI_COLOR_ATLAS_DIM ? UI_COLOR_ATLAS_DIM : t->color_dirty_y1;
    t->color_dirty_y0 = UI_COLOR_ATLAS_DIM;
    t->color_dirty_y1 = 0;
    return true;
}

const uint8_t *ui_text_color_atlas(const UiText *t) {
    return t ? t->color_atlas : NULL;
}

// Matches ui.engine.size_pt_to_milli in pkg/ui/gpu/abi.blood for finite sizes; invalid/non-finite sizes return 0.
static uint16_t ft_size_milli(float size_pt) {
    if (!(size_pt > 0.0f) || !isfinite(size_pt)) return 0u;
    if (size_pt >= 1023.984375f) return 65535u;
    long long sm = llround((double)size_pt * 64.0);
    if (sm < 1) sm = 1;
    return (uint16_t)sm;
}

bool ui_text_font_metrics(UiText *t, float size_pt, uint32_t face, float out[4]) {
    if (!t || !out) return false;
    uint16_t sm = ft_size_milli(size_pt);
    if (sm == 0u) return false;
    // Clamp out-of-range face slots to 0 so face == UI_FACE_SLOTS never selects FALLBACK_SLOT.
    uint32_t slot = face < UI_FACE_SLOTS ? face : 0u;
    if (slot < UI_FACE_USER && sm < UI_FACE_SYSTEM_MIN_MILLI) sm = UI_FACE_SYSTEM_MIN_MILLI;
    SizedFont *f = get_font(t, slot, sm);
    if (!f) return false;
    float sc = (isfinite(t->scale) && t->scale > 0.0f) ? t->scale : 1.0f;
    float asc = f->ascent_px / sc;
    float desc = fmaxf(f->descent_px / sc, 0.0f);
    float line = fmaxf(f->line_px / sc, asc + desc);
    float lead = fmaxf(line - asc - desc, 0.0f);
    float cap = fmaxf(f->cap_px / sc, 0.0f);
    if (!isfinite(asc) || !(asc > 0.0f) || !isfinite(desc) || !isfinite(lead) || !isfinite(cap)) {
        return false;
    }
    out[0] = asc;
    out[1] = desc;
    out[2] = lead;
    out[3] = cap;
    return true;
}

#else
#include <errno.h>

UiText *ui_text_create(float scale) {
    (void)scale;
    errno = ENOSYS;
    return NULL;
}

void ui_text_destroy(UiText *t) {
    (void)t;
}

void ui_text_set_scale(UiText *t, float scale) {
    (void)t; (void)scale;
}

bool ui_text_begin_frame(UiText *t) {
    (void)t;
    return false;
}

bool ui_text_register_face(UiText *t, uint32_t face, const uint8_t *spec, uint64_t spec_len, uint32_t weight) {
    (void)t; (void)face; (void)spec; (void)spec_len; (void)weight;
    errno = ENOSYS;
    return false;
}

bool ui_text_face_features(UiText *t, uint32_t face, const uint8_t *features, uint64_t features_len) {
    (void)t; (void)face; (void)features; (void)features_len;
    return false;
}

uint32_t ui_text_shape(
    UiText *t,
    const TextRun *runs, uint32_t run_count,
    const uint8_t *text_bytes, uint64_t text_len,
    bool overlay,
    GlyphInst *out, uint32_t start, uint32_t cap,
    ClipRect *clips, uint32_t *clip_count, uint32_t clip_cap, uint32_t frame_clips
) {
    return ui_text_shape_band(t, runs, run_count, text_bytes, text_len, overlay,
        out, start, cap, clips, clip_count, clip_cap, frame_clips, -1);
}

uint32_t ui_text_shape_band(
    UiText *t,
    const TextRun *runs, uint32_t run_count,
    const uint8_t *text_bytes, uint64_t text_len,
    bool overlay,
    GlyphInst *out, uint32_t start, uint32_t cap,
    ClipRect *clips, uint32_t *clip_count, uint32_t clip_cap, uint32_t frame_clips,
    int32_t want_band
) {
    (void)t; (void)runs; (void)run_count; (void)text_bytes; (void)text_len;
    (void)overlay; (void)out; (void)start; (void)cap;
    (void)clips; (void)clip_count; (void)clip_cap; (void)frame_clips; (void)want_band;
    errno = ENOSYS;
    return 0;
}

bool ui_text_take_dirty(UiText *t, uint32_t *y0, uint32_t *y1) {
    (void)t; (void)y0; (void)y1;
    errno = ENOSYS;
    return false;
}

const uint8_t *ui_text_atlas(const UiText *t) {
    (void)t;
    errno = ENOSYS;
    return NULL;
}

bool ui_text_take_color_dirty(UiText *t, uint32_t *y0, uint32_t *y1) {
    (void)t; (void)y0; (void)y1;
    errno = ENOSYS;
    return false;
}

const uint8_t *ui_text_color_atlas(const UiText *t) {
    (void)t;
    errno = ENOSYS;
    return NULL;
}

bool ui_text_font_metrics(UiText *t, float size_pt, uint32_t face, float out[4]) {
    (void)t; (void)size_pt; (void)face; (void)out;
    errno = ENOSYS;
    return false;
}
#endif
