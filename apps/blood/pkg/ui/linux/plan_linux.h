// What plan_linux.c offers the shaper and the measurer: the book of faces that stand in for a
// slot's own, and shaping by a plan the Blood side makes (text/plan.blood).
#ifndef UI_LINUX_PLAN_H
#define UI_LINUX_PLAN_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// A plan has at most this many segments; a line with more keeps its last face to its end.
#define UI_PLAN_SEGS 256u

bool ui_plan_ready(void);
// `Window.font` on slot `UI_FACE_HOOKS` hands over a Blood function by name ("plan", "stops"),
// or the planner's box ("box"; "box?" asks whether there is one yet). Answers 1, or for "box?"
// whether there is.
uint64_t ui_plan_hook(const uint8_t *name, uint64_t name_len, uint64_t addr);
#define UI_FACE_HOOKS 0x100000000uLL

// A run needs no plan when every scalar in it is one a Latin face shapes left to right by
// itself: below U+0590, or punctuation, arrows and symbols (U+2000..U+2FFF), or the private use
// icons live in. Anything else (Hebrew and Arabic on, CJK, emoji's selectors) is the planner's.
// A plain run that still lacks a glyph goes to the planner too.
static inline bool ui_plan_plain(const uint8_t *s, uint32_t len) {
    for (uint32_t i = 0; i < len; i++) {
        uint8_t b = s[i];
        if (b < 0xD6u || b == 0xE2u || b == 0xEEu) continue;
        if (b == 0xEFu && i + 1u < len && s[i + 1u] >= 0x80u && s[i + 1u] <= 0xA3u) continue;
        return false;
    }
    return true;
}

#if UI_LINUX_HAS_TEXT
#include <ft2build.h>
#include FT_FREETYPE_H
#include <hb.h>
#include <hb-ft.h>
#include "face_style_linux.h"

#define UI_BOOK_PATH_CAP 1024u
#define UI_BOOK_COLOR    0x01u
// Bitmap strikes only (a colour emoji face): one size, scaled to the size asked for.
#define UI_BOOK_STRIKES  0x02u
#define UI_BOOK_MONO     0x04u
#define UI_BOOK_SERIF    0x08u

typedef struct {
    char        path[UI_BOOK_PATH_CAP];
    int         index;
    uint8_t     flags;
    char        family[64];
    // `wght` for a variable file; nothing else is asked of a stand-in face.
    UiFaceStyle st;
} UiBookFace;

// The book number of a face file an app registered, made on first sight.
uint32_t ui_book_of_file(FT_Face face, const char *path, int index);
const UiBookFace *ui_book_face(uint32_t id);

typedef uint64_t (*UiPlanFn)(
    const uint8_t *text, size_t len, uint64_t primary, uint64_t style, uint64_t base,
    uint64_t box, uint32_t *out, size_t cap
);
typedef uint64_t (*UiStopsFn)(
    const uint8_t *text, size_t len, const uint32_t *clusters, size_t n, const float *advances, size_t na,
    const uint8_t *levels, size_t nl, uint64_t rtl, uint64_t box, const uint64_t *bytes, size_t count, float *out, size_t cap
);

// One face at the size being shaped, as its owner (the shaper or the measurer) holds it. `k`
// scales what HarfBuzz reports to pixels: 1, or less for a bitmap strike larger than the size.
typedef struct {
    hb_font_t          *hb;
    float               k;
    const hb_feature_t *feats;
    unsigned int        nfeat;
    // The run's letter spacing in pixels: so much after every cluster.
    float               track;
    void               *tag;
} UiPlanFont;

// Face `book` at the run's size; 0 is the run's own face.
typedef bool (*UiPlanFontFn)(void *ctx, uint32_t book, UiPlanFont *out);

typedef struct {
    uint32_t gid, cluster;
    float    adv, dx, dy;
    void    *tag;
    // The bidirectional level of the glyph's run: odd reads right to left.
    uint8_t  level;
} UiPlanGlyph;

uint32_t ui_plan_style(FT_Face face, const UiFaceStyle *st);

// Shapes `s` by the planner's segments into `out`, left to right as the line is drawn. Answers
// the glyph count, or 0 when there is no planner or it had nothing to say; `rtl` is whether the
// line as a whole reads right to left.
uint32_t ui_plan_shape(
    hb_buffer_t *buf, UiPlanFontFn font, void *ctx, uint32_t primary, uint32_t style,
    const uint8_t *s, uint32_t len, uint32_t base, UiPlanGlyph *out, uint32_t cap, float *width_px, bool *rtl
);

uint64_t ui_plan_stops(
    const uint8_t *s, uint32_t len, const UiPlanGlyph *glyphs, uint32_t n, bool rtl, float scale,
    const uint64_t *bytes, uint64_t count, float *out, uint64_t cap
);
#endif

#endif
