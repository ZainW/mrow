// What a registered face slot asks of its font file beyond the file itself: a place on a variable
// font's weight axis, a synthetic slant, OpenType features, and letter spacing. Shared by the shaper
// (text_linux.c) and the measurer (wgpu_linux.c), which each open their own FT_Face and must set
// it the same way or widths and glyphs disagree.
#ifndef UI_LINUX_FACE_STYLE_H
#define UI_LINUX_FACE_STYLE_H

#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <ft2build.h>
#include FT_FREETYPE_H
#include FT_MULTIPLE_MASTERS_H
#include FT_TRUETYPE_TABLES_H
#include FT_TRUETYPE_TAGS_H
#include FT_GASP_H
#include <hb.h>
#include <hb-ft.h>
#include <hb-ot.h>

#define UI_FACE_FEATS 8u
#define UI_FACE_FEATS_CAP 96u
// The ligatures letter spacing turns off, as CSS's does and Rune's (Parley's) with it.
#define UI_FACE_TRACK_OFF 4u
// A slanted face with no italic of its own leans 12 degrees, as FreeType's own oblique does.
#define UI_FACE_OBLIQUE_SHEAR 0x0366A

// How much finer than FreeType's 64ths of a pixel an outline face is shaped in.
#define UI_FACE_HB_FINE 64

typedef struct {
    // The `wght` design coordinate, or 0 to leave the file's default.
    uint16_t     wght;
    bool         oblique;
    // The app filled this slot itself; a system face the window looked up isn't one.
    bool         registered;
    // Points of space after every cluster (a `track=-0.2` entry of the feature list); 0 for none.
    float        track_pt;
    uint32_t     nfeat;
    hb_feature_t feats[UI_FACE_FEATS + UI_FACE_TRACK_OFF];
    // The features as given, kept so a slot rebound to another file keeps them.
    char         feats_src[UI_FACE_FEATS_CAP];
} UiFaceStyle;

// Whether a face says it is for Chinese, Japanese or Korean (OS/2 ulUnicodeRange2: Hiragana,
// Hangul syllables, the unified ideographs).
static inline bool ui_face_is_cjk(FT_Face face) {
    if (!face || !FT_IS_SFNT(face)) return false;
    const TT_OS2 *os2 = (const TT_OS2 *)FT_Get_Sfnt_Table(face, FT_SFNT_OS2);
    return os2 && os2->version != 0xFFFFu && (os2->ulUnicodeRange2 & ((1uL << 17) | (1uL << 24) | (1uL << 27))) != 0u;
}

// The size up to which a Chinese, Japanese or Korean face is fitted to the grid, in pixels an em.
#define UI_FACE_CJK_FIT_PPEM 24.0f

// Whether a glyph of `face` at `ppem` pixels an em is drawn from a whole pixel, the nearest, and
// not from a quarter: dense ideographs keep their strokes on the grid only from there.
static inline bool ui_face_whole_pens(FT_Face face, float ppem) {
    return isfinite(ppem) && ppem > 0.0f && ppem <= UI_FACE_CJK_FIT_PPEM && ui_face_is_cjk(face);
}

// How long one of a face's sfnt tables is; 0 when it has none.
static inline FT_ULong ui_face_table_len(FT_Face face, FT_ULong tag) {
    FT_ULong len = 0;
    return FT_Load_Sfnt_Table(face, tag, 0, NULL, &len) == 0 ? len : 0u;
}

// FT_Load_Glyph's flags for the raster of an outline glyph of `face` at `ppem` pixels an em: how
// its outline meets the pixel grid. It was FreeType's light hinting for every face, which is its
// autohinter for a TrueType face whether or not the face has instructions of its own, so every
// face had its heights moved onto the grid at every size. Rune's text on Linux is Chromium's on
// Windows (its `WindfoilChromium` look, `OutlineHint::DirectWrite`), and this is that rule, so a
// glyph is the same shape in both:
//   - a Chinese, Japanese or Korean face up to 24 pixels an em runs its TrueType instructions as
//     for an LCD, or with none to run is fitted by the light autohinter; above that size, and
//     with CFF outlines at any, it draws its design outline;
//   - any other face with TrueType instructions (an `fpgm` table) runs them where its `gasp`
//     table asks for grid fitting at the size (a face with no `gasp` asks everywhere), as
//     greyscale ClearType does: FreeType's interpreter 40 under its normal target, which moves
//     points up and down only;
//   - every other face draws its design outline.
// An outline face's embedded bitmap strikes are never taken: a colour face has its own path, and
// Rune draws outlines. A face that is only bitmaps has nothing else to give, and loads as it did.
static inline FT_Int32 ui_face_raster_flags(FT_Face face, float ppem) {
    const FT_Int32 plain = FT_LOAD_NO_BITMAP | FT_LOAD_NO_HINTING;
    const FT_Int32 own = FT_LOAD_NO_BITMAP | FT_LOAD_NO_AUTOHINT;
    if (face && !FT_IS_SCALABLE(face)) return FT_LOAD_DEFAULT;
    if (!face || !FT_IS_SFNT(face) || !isfinite(ppem) || !(ppem > 0.0f)) return plain;
    if (ui_face_table_len(face, TTAG_glyf) == 0u) return plain;
    bool fpgm = ui_face_table_len(face, TTAG_fpgm) > 0u;
    if (ui_face_is_cjk(face)) {
        if (ppem > UI_FACE_CJK_FIT_PPEM) return plain;
        const TT_MaxProfile *maxp = (const TT_MaxProfile *)FT_Get_Sfnt_Table(face, FT_SFNT_MAXP);
        bool instructed = fpgm || ui_face_table_len(face, TTAG_prep) > 0u || (maxp && maxp->maxSizeOfInstructions > 0u);
        return instructed ? (own | FT_LOAD_TARGET_LCD) : (FT_LOAD_NO_BITMAP | FT_LOAD_FORCE_AUTOHINT | FT_LOAD_TARGET_LIGHT);
    }
    if (!fpgm) return plain;
    FT_Int gasp = FT_Get_Gasp(face, (FT_UInt)lroundf(ppem));
    if (gasp == FT_GASP_NO_TABLE || (gasp & (FT_GASP_DO_GRIDFIT | FT_GASP_SYMMETRIC_GRIDFIT)) != 0) return own | FT_LOAD_TARGET_NORMAL;
    return plain;
}

// Window.font's weight: 0..3 are regular, medium, semibold and bold (400..700); 10..99 are a
// `wght` coordinate in tens (45 is 450).
static inline uint16_t ui_face_wght(uint32_t weight) {
    if (weight <= 3u) return (uint16_t)(400u + 100u * weight);
    if (weight >= 10u && weight <= 99u) return (uint16_t)(weight * 10u);
    return 0u;
}

// One number for everything in a style that changes an advance or a raster.
static inline uint64_t ui_face_style_key(const UiFaceStyle *st) {
    if (!st) return 0uLL;
    uint64_t hv = 14695981039346656037uLL;
    hv = (hv ^ st->wght) * 1099511628211uLL;
    hv = (hv ^ (st->oblique ? 1u : 0u)) * 1099511628211uLL;
    for (uint32_t i = 0; i < UI_FACE_FEATS_CAP && st->feats_src[i]; i++) {
        hv = (hv ^ (uint8_t)st->feats_src[i]) * 1099511628211uLL;
    }
    return hv;
}

// A spec's `#oblique` ending asks for the synthetic slant; answers the spec's length without it.
static inline uint64_t ui_face_spec_split(const uint8_t *spec, uint64_t len, bool *oblique) {
    static const char tail[] = "#oblique";
    uint64_t n = sizeof(tail) - 1u;
    *oblique = false;
    if (len > n && memcmp(spec + len - n, tail, (size_t)n) == 0) {
        *oblique = true;
        return len - n;
    }
    return len;
}

// A HarfBuzz font made from a FreeType face works in FreeType's 26.6 pixels, so every advance is
// rounded to a 64th of a pixel. A Geist Mono cell at 12 points and twice the scale is 14.4 px and
// came out 14.40625: a third of a point over a hundred columns, and the line that long ends a
// pixel late. An outline face is shaped from its own tables instead (hb-ot, with the variation
// coordinates the FreeType face gave it), in units `UI_FACE_HB_FINE` times finer. A face of bitmap
// strikes keeps FreeType's numbers. Answers what `value / 64` from HarfBuzz is multiplied by to
// be FreeType's pixels; call it once, on the font as `hb_ft_font_create_referenced` made it.
static inline float ui_face_fine_advances(hb_font_t *hb, FT_Face face) {
    if (!hb || !face || !FT_IS_SCALABLE(face)) return 1.0f;
    int xs = 0, ys = 0;
    hb_font_get_scale(hb, &xs, &ys);
    if (xs <= 0 || ys <= 0 || xs > 0x7FFFFFFF / UI_FACE_HB_FINE || ys > 0x7FFFFFFF / UI_FACE_HB_FINE) return 1.0f;
    hb_font_set_scale(hb, xs * UI_FACE_HB_FINE, ys * UI_FACE_HB_FINE);
    hb_ot_font_set_funcs(hb);
    return 1.0f / (float)UI_FACE_HB_FINE;
}

// What a slot's letter spacing comes to in pixels, at `px_per_pt` pixels a point.
static inline float ui_face_track_px(const UiFaceStyle *st, float px_per_pt) {
    return st ? st->track_pt * px_per_pt : 0.0f;
}

// A `track=<points>` entry: the slot's letter spacing, which is no OpenType feature (a tag has
// four letters at most, so it can be mistaken for none). True when `s[a..b]` is one, well formed.
static inline bool ui_face_parse_track(const uint8_t *s, uint64_t a, uint64_t b, float *out) {
    static const char head[] = "track=";
    uint64_t n = sizeof(head) - 1u;
    if (b - a <= n || b - a >= n + 16u || memcmp(s + a, head, (size_t)n) != 0) return false;
    char num[16];
    memcpy(num, s + a + n, (size_t)(b - a - n));
    num[b - a - n] = 0;
    char *end = NULL;
    float v = strtof(num, &end);
    if (!end || *end != 0 || !isfinite(v) || v < -8.0f || v > 64.0f) return false;
    *out = v;
    return true;
}

// Comma-separated features as HarfBuzz reads them ("tnum", "-liga", "ss01=1"), and `track=-0.2`
// for letter spacing in points. False when one does not parse or there are more than a slot
// holds; an empty list clears.
static inline bool ui_face_parse_features(const uint8_t *s, uint64_t len, UiFaceStyle *st) {
    if (len >= UI_FACE_FEATS_CAP) return false;
    hb_feature_t out[UI_FACE_FEATS + UI_FACE_TRACK_OFF];
    uint32_t n = 0;
    uint64_t at = 0;
    float track = 0.0f;
    while (at < len) {
        uint64_t end = at;
        while (end < len && s[end] != ',') end++;
        uint64_t a = at, b = end;
        while (a < b && s[a] == ' ') a++;
        while (b > a && s[b - 1u] == ' ') b--;
        if (b > a && b - a > 6u && memcmp(s + a, "track=", 6u) == 0) {
            if (!ui_face_parse_track(s, a, b, &track)) return false;
        } else if (b > a) {
            if (n >= UI_FACE_FEATS || !hb_feature_from_string((const char *)s + a, (int)(b - a), &out[n])) return false;
            n++;
        }
        at = end + 1u;
    }
    if (track != 0.0f) {
        static const char *const off[UI_FACE_TRACK_OFF] = { "-liga", "-clig", "-dlig", "-hlig" };
        for (uint32_t i = 0; i < UI_FACE_TRACK_OFF; i++) {
            if (hb_feature_from_string(off[i], -1, &out[n])) n++;
        }
    }
    memcpy(st->feats, out, sizeof(out[0]) * n);
    st->nfeat = n;
    st->track_pt = track;
    memset(st->feats_src, 0, sizeof(st->feats_src));
    if (len > 0) memcpy(st->feats_src, s, (size_t)len);
    return true;
}

// Sets a registered slot's variable font for this style at this size: `wght` from the style and
// `opsz` to the point size (as CSS's optical sizing does); every other axis stays where the face
// has it. A static font, and a face with no slot style (a system face, which may be a named
// instance of a variable file), is left alone. Call before the HarfBuzz font is made from the face.
static inline void ui_face_apply_axes(FT_Library lib, FT_Face face, const UiFaceStyle *st, float size_pt) {
    if (!lib || !face || !st || !FT_HAS_MULTIPLE_MASTERS(face)) return;
    FT_MM_Var *mm = NULL;
    if (FT_Get_MM_Var(face, &mm) != 0 || !mm) return;
    FT_Fixed coords[16];
    FT_UInt n = mm->num_axis < 16u ? mm->num_axis : 16u;
    if (FT_Get_Var_Design_Coordinates(face, n, coords) != 0) {
        for (FT_UInt i = 0; i < n; i++) coords[i] = mm->axis[i].def;
    }
    bool moved = false;
    for (FT_UInt i = 0; i < n; i++) {
        const FT_Var_Axis *ax = &mm->axis[i];
        FT_Fixed v = coords[i];
        if (ax->tag == FT_MAKE_TAG('w', 'g', 'h', 't') && st->wght != 0u) {
            v = (FT_Fixed)st->wght << 16;
        } else if (ax->tag == FT_MAKE_TAG('o', 'p', 's', 'z') && isfinite(size_pt) && size_pt > 0.0f) {
            v = (FT_Fixed)lrintf(size_pt * 65536.0f);
        }
        if (v < ax->minimum) v = ax->minimum;
        if (v > ax->maximum) v = ax->maximum;
        if (v != coords[i]) moved = true;
        coords[i] = v;
    }
    if (moved) FT_Set_Var_Design_Coordinates(face, n, coords);
    FT_Done_MM_Var(lib, mm);
}

// A face core the shaper already made (text_linux.c), borrowed by the measurer so widths and
// glyphs come from one FreeType face and HarfBuzz font. Acquire for a registered slot (0 or
// UI_FACE_USER..UI_FACE_SLOTS-1) or a book face's slot (UI_FACE_SLOTS + book) at a size in
// sixty-fourths of a point; NULL for a system/fallback face or one that will not open. The measurer
// releases it when it drops the face. The caller is on the thread that lays out and shapes.
typedef struct UiTextFace UiTextFace;
UiTextFace *ui_text_face_acquire(UiText *t, uint32_t slot, uint16_t size_milli);
void ui_text_face_release(UiText *t, UiTextFace *f);
FT_Face ui_text_face_ft(const UiTextFace *f);
hb_font_t *ui_text_face_hb(const UiTextFace *f);
float ui_text_face_k(const UiTextFace *f);
float ui_text_face_fine(const UiTextFace *f);
uint32_t ui_text_face_book(const UiTextFace *f);

#endif
