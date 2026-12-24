// Native macOS accessibility cache (pkg/ui/mac/a11y_mac.m):
// Keeps the tree ui.engine.Access's diffs (UiA11yNode) describe in a plain table, and makes a
// persistent NSAccessibilityElement of a node once a reader asks for it. A picture then costs a
// few copies while nobody listens, and an answer is always the tree as it is.
// Works headless when ns_view_or_null == NULL (zero display wakes or AppKit windows).
#if !__has_feature(objc_arc)
#error "pkg/ui/mac requires -fobjc-arc"
#endif
#import <Cocoa/Cocoa.h>
#include <limits.h>
#include <math.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>
#include "ui_abi.h"

typedef struct {
    int32_t x;
    int32_t y;
    int32_t w;
    int32_t h;
} UiCursorRect;
_Static_assert(sizeof(UiCursorRect) == 16, "UiCursorRect must have no padding");

#define A11Y_MAX_PARENT_DEPTH 128u

@class UiA11yStore;

static NSAccessibilityRole ns_role_for(uint8_t role) {
    switch (role) {
        case UI_A11Y_ROLE_GROUP:       return NSAccessibilityGroupRole;
        case UI_A11Y_ROLE_GRID:        return NSAccessibilityGridRole;
        case UI_A11Y_ROLE_SCROLL_VIEW: return NSAccessibilityScrollAreaRole;
        case UI_A11Y_ROLE_LIST:        return NSAccessibilityListRole;
        case UI_A11Y_ROLE_LIST_ITEM:   return NSAccessibilityRowRole;
        case UI_A11Y_ROLE_HEADING:     return NSAccessibilityStaticTextRole;
        case UI_A11Y_ROLE_LABEL:       return NSAccessibilityStaticTextRole;
        case UI_A11Y_ROLE_BUTTON:      return NSAccessibilityButtonRole;
        case UI_A11Y_ROLE_TEXT_FIELD:  return NSAccessibilityTextFieldRole;
        case UI_A11Y_ROLE_SWITCH:      return NSAccessibilityCheckBoxRole;
        case UI_A11Y_ROLE_DIALOG:      return NSAccessibilityGroupRole;
        case UI_A11Y_ROLE_EMBED:       return NSAccessibilityGroupRole;
        case UI_A11Y_ROLE_IMAGE:       return NSAccessibilityImageRole;
        case UI_A11Y_ROLE_LINK:        return NSAccessibilityLinkRole;
        case UI_A11Y_ROLE_OPTION:      return NSAccessibilityRowRole;
        case UI_A11Y_ROLE_LIST_BOX:    return NSAccessibilityListRole;
        case UI_A11Y_ROLE_STATUS:
        case UI_A11Y_ROLE_ALERT:
        case UI_A11Y_ROLE_NOTE:
        case UI_A11Y_ROLE_TOOLTIP:     return NSAccessibilityStaticTextRole;
        case UI_A11Y_ROLE_TAB:
        case UI_A11Y_ROLE_RADIO:       return NSAccessibilityRadioButtonRole;
        case UI_A11Y_ROLE_TAB_LIST:    return NSAccessibilityTabGroupRole;
        case UI_A11Y_ROLE_CHECKBOX:    return NSAccessibilityCheckBoxRole;
        case UI_A11Y_ROLE_TREE:        return NSAccessibilityOutlineRole;
        case UI_A11Y_ROLE_TREE_ITEM:   return NSAccessibilityRowRole;
        case UI_A11Y_ROLE_MENU:        return NSAccessibilityMenuRole;
        case UI_A11Y_ROLE_MENU_ITEM:   return NSAccessibilityMenuItemRole;
        case UI_A11Y_ROLE_SEPARATOR:   return NSAccessibilitySplitterRole;
        default:                       return NSAccessibilityGroupRole;
    }
}

// Static text says its words as its value.
static bool role_is_text(uint8_t role) {
    return role == UI_A11Y_ROLE_LABEL || role == UI_A11Y_ROLE_HEADING || role == UI_A11Y_ROLE_STATUS ||
        role == UI_A11Y_ROLE_ALERT || role == UI_A11Y_ROLE_NOTE || role == UI_A11Y_ROLE_TOOLTIP;
}

// Something with a state is named by its title and says the state as a number.
static bool role_is_choice(uint8_t role) {
    return role == UI_A11Y_ROLE_SWITCH || role == UI_A11Y_ROLE_CHECKBOX || role == UI_A11Y_ROLE_RADIO || role == UI_A11Y_ROLE_TAB;
}

static NSString *utf8_slice(const uint8_t *bytes, uint64_t total, uint32_t at, uint32_t len) {
    if (!bytes || len == 0u) return @"";
    uint64_t start = (uint64_t)at;
    uint64_t span = (uint64_t)len;
    if (start > total || span > total - start) return @"";
    NSString *s = [[NSString alloc] initWithBytes:bytes + start
                                           length:(NSUInteger)span
                                         encoding:NSUTF8StringEncoding];
    if (!s) {
        // Invalid UTF-8 bytes fall back to lossy ASCII '?' replacement rather than returning nil.
        NSMutableString *safe = [NSMutableString stringWithCapacity:(NSUInteger)span];
        for (uint64_t i = 0; i < span; i++) {
            uint8_t b = bytes[start + i];
            unichar ch = (b < 128u) ? (unichar)b : (unichar)'?';
            [safe appendFormat:@"%C", ch];
        }
        return safe;
    }
    return s;
}

#define A11Y_NONE UINT32_MAX

typedef struct {
    uint64_t id, parent;
    uint64_t seen, added;       // the updates that last named it, and that brought it
    float    x, y, w, h;
    uint32_t pos, set;
    uint32_t label_len, value_len, text_cap;
    uint32_t at;                // its place in the order of declaration
    uint32_t kids_at, kids_n;   // its children in Links, and scratch for a reordering
    uint8_t  role, flags, visit;
    uint8_t *text;              // the label, then the value
    void    *element;           // the retained UiA11yElement, once a reader has asked
} A11yRec;

@interface UiA11yElement : NSAccessibilityElement
@property (nonatomic, weak)   UiA11yStore *store;
@property (nonatomic, assign) uint64_t     nodeId;
// What a removed element says it was.
@property (nonatomic, assign) uint8_t      goneRole;
- (void)invalidateElement:(uint8_t)role;
@end

@interface UiA11yStore : NSObject {
@public
    A11yRec  *_recs;            // by slot; a free one has id 0
    uint32_t  _slots, _slot_cap;
    uint32_t *_freed;
    uint32_t  _freed_n;
    uint32_t *_table;           // slot by id, open addressing
    uint32_t  _table_cap;
    uint32_t *_order;           // slots as declared
    uint32_t  _order_n;
    uint32_t *_links;           // each node's children, then the roots, by slot
    uint32_t  _roots_at, _roots_n;
    uint32_t  _fields;          // how many are text fields
    bool      _links_stale;
    bool      _asked;           // a reader has asked for something
}
@property (nonatomic, weak)   NSView *hostView;
@property (nonatomic, assign) UiA11yActionCb actionCb;
@property (nonatomic, assign) void *actionCtx;
@property (nonatomic, assign) float uiScale;
@property (nonatomic, assign) uint64_t focusId;
@property (nonatomic, assign) uint64_t updateSeq;
@property (nonatomic, strong) NSArray<UiA11yElement *> *lastRoots;   // the answer last given, kept while it's read
- (NSRect)viewFrameForRec:(const A11yRec *)r;
- (NSRect)screenFrameForRec:(const A11yRec *)r;
- (void)emitAction:(uint32_t)action nodeId:(uint64_t)nodeId;
@end

static inline uint32_t a11y_home(const UiA11yStore *st, uint64_t id) {
    uint64_t h = id;
    h = (h ^ (h >> 30)) * 0xbf58476d1ce4e5b9uLL;
    h = (h ^ (h >> 27)) * 0x94d049bb133111ebuLL;
    return (uint32_t)(h ^ (h >> 31)) & (st->_table_cap - 1u);
}

static uint32_t a11y_find(const UiA11yStore *st, uint64_t id) {
    if (!st || id == 0uLL || st->_table_cap == 0u) return A11Y_NONE;
    for (uint32_t i = a11y_home(st, id);; i = (i + 1u) & (st->_table_cap - 1u)) {
        uint32_t slot = st->_table[i];
        if (slot == A11Y_NONE || st->_recs[slot].id == id) return slot;
    }
}

static void a11y_table_put(UiA11yStore *st, uint32_t slot) {
    uint32_t i = a11y_home(st, st->_recs[slot].id);
    while (st->_table[i] != A11Y_NONE) i = (i + 1u) & (st->_table_cap - 1u);
    st->_table[i] = slot;
}

// Closes the gap a deleted id leaves, so a search never needs a marker for it.
static void a11y_table_drop(UiA11yStore *st, uint64_t id) {
    uint32_t mask = st->_table_cap - 1u, i = a11y_home(st, id);
    while (st->_table[i] != A11Y_NONE && st->_recs[st->_table[i]].id != id) i = (i + 1u) & mask;
    if (st->_table[i] == A11Y_NONE) return;
    for (uint32_t j = (i + 1u) & mask; st->_table[j] != A11Y_NONE; j = (j + 1u) & mask) {
        uint32_t home = a11y_home(st, st->_recs[st->_table[j]].id);
        if (((j - home) & mask) >= ((j - i) & mask)) { st->_table[i] = st->_table[j]; i = j; }
    }
    st->_table[i] = A11Y_NONE;
}

// Room for `more` nodes beside the ones there, before any is touched.
static bool a11y_reserve(UiA11yStore *st, uint64_t more) {
    uint64_t need = (uint64_t)st->_order_n + more;
    if (need > (1u << 28)) return false;
    if (need > st->_slot_cap) {
        uint32_t cap = st->_slot_cap ? st->_slot_cap : 64u;
        while (cap < need) cap *= 2u;
        A11yRec *recs = realloc(st->_recs, (size_t)cap * sizeof(A11yRec));
        if (recs) st->_recs = recs;
        uint32_t *freed = realloc(st->_freed, (size_t)cap * sizeof(uint32_t));
        if (freed) st->_freed = freed;
        uint32_t *order = realloc(st->_order, (size_t)cap * sizeof(uint32_t));
        if (order) st->_order = order;
        uint32_t *links = realloc(st->_links, (size_t)cap * sizeof(uint32_t));
        if (links) st->_links = links;
        uint32_t *table = malloc((size_t)cap * 2u * sizeof(uint32_t));
        if (!recs || !freed || !order || !links || !table) { free(table); return false; }
        free(st->_table);
        st->_table = table;
        st->_table_cap = cap * 2u;
        memset(table, 0xFF, (size_t)st->_table_cap * sizeof(uint32_t));
        st->_slot_cap = cap;
        for (uint32_t i = 0u; i < st->_order_n; i++) a11y_table_put(st, st->_order[i]);
    }
    return true;
}

static UiA11yElement *a11y_element(UiA11yStore *st, uint32_t slot);
static void a11y_link(UiA11yStore *st);

static const A11yRec *a11y_rec(UiA11yStore *st, uint64_t id) {
    uint32_t slot = a11y_find(st, id);
    return slot == A11Y_NONE ? NULL : &st->_recs[slot];
}

static uint32_t a11y_kid_count(UiA11yStore *st, const A11yRec *r) {
    if (!r) return 0u;
    if (st->_links_stale) a11y_link(st);
    return r->kids_n;
}

static NSArray<UiA11yElement *> *a11y_elements(UiA11yStore *st, uint32_t at, uint32_t n) {
    NSMutableArray<UiA11yElement *> *out = [NSMutableArray arrayWithCapacity:n];
    for (uint32_t i = 0u; i < n; i++) [out addObject:a11y_element(st, st->_links[at + i])];
    return out;
}

static NSString *rec_label(const A11yRec *r) {
    return r ? utf8_slice(r->text, r->text_cap, 0u, r->label_len) : @"";
}

static NSString *rec_value(const A11yRec *r) {
    return r ? utf8_slice(r->text, r->text_cap, r->label_len, r->value_len) : @"";
}

@implementation UiA11yElement

- (instancetype)initWithNodeId:(uint64_t)nid store:(UiA11yStore *)store {
    self = [super init];
    if (self) {
        _nodeId = nid;
        _store = store;
    }
    return self;
}

- (const A11yRec *)rec { return a11y_rec(self.store, self.nodeId); }
- (uint8_t)roleRaw { const A11yRec *r = [self rec]; return r ? r->role : self.goneRole; }
- (uint8_t)flagsRaw { const A11yRec *r = [self rec]; return r ? r->flags : UI_A11Y_FLAG_DISABLED; }
- (uint32_t)posInSet { const A11yRec *r = [self rec]; return r ? r->pos : 0u; }
- (uint32_t)setSize { const A11yRec *r = [self rec]; return r ? r->set : 0u; }
- (NSString *)labelText { return rec_label([self rec]); }
- (NSString *)valueText { return rec_value([self rec]); }
- (uint32_t)kidCount { UiA11yStore *st = self.store; return a11y_kid_count(st, a11y_rec(st, self.nodeId)); }

- (BOOL)isAccessibilityElement {
    return YES;
}

- (NSAccessibilityRole)accessibilityRole {
    // Words with something inside them are a group, whose parts can be reached.
    if (role_is_text(self.roleRaw) && self.roleRaw > UI_A11Y_ROLE_EMBED && self.kidCount > 0) return NSAccessibilityGroupRole;
    return ns_role_for(self.roleRaw);
}

- (NSAccessibilitySubrole)accessibilitySubrole {
    if (self.roleRaw == UI_A11Y_ROLE_LIST_ITEM || self.roleRaw == UI_A11Y_ROLE_OPTION) return NSAccessibilityTableRowSubrole;
    if (self.roleRaw == UI_A11Y_ROLE_TREE_ITEM) return NSAccessibilityOutlineRowSubrole;
    if (self.roleRaw == UI_A11Y_ROLE_TAB) return NSAccessibilityTabButtonSubrole;
    if (self.roleRaw == UI_A11Y_ROLE_DIALOG) return NSAccessibilityDialogSubrole;
    return nil;
}

- (NSString *)accessibilityRoleDescription {
    if (self.roleRaw == UI_A11Y_ROLE_HEADING) return @"heading";
    if (self.roleRaw == UI_A11Y_ROLE_DIALOG) return @"dialog";
    if (self.setSize > 0u && self.posInSet > 0u && self.roleRaw > UI_A11Y_ROLE_EMBED) {
        return [NSString stringWithFormat:@"%@, %u of %u",
            NSAccessibilityRoleDescription(self.accessibilityRole, self.accessibilitySubrole), self.posInSet, self.setSize];
    }
    if (self.setSize > 0u && self.posInSet > 0u) {
        return [NSString stringWithFormat:@"%u of %u", self.posInSet, self.setSize];
    }
    return NSAccessibilityRoleDescription(self.accessibilityRole, self.accessibilitySubrole);
}

// Avoid duplicate VoiceOver speech: buttons speak via accessibilityTitle, static text
// (label/heading) speaks via accessibilityValue when valueText is empty, and matching
// labelText/valueText pairs are exposed only once.
- (NSString *)accessibilityLabel {
    if (self.labelText.length == 0) return nil;
    if (self.roleRaw == UI_A11Y_ROLE_BUTTON) return nil;
    // A switch speaks its label through accessibilityTitle and its state through the @0/@1 value.
    if (role_is_choice(self.roleRaw) || self.roleRaw == UI_A11Y_ROLE_MENU_ITEM) return nil;
    if (role_is_text(self.roleRaw) && self.kidCount == 0 && self.valueText.length == 0) {
        return nil;
    }
    if (self.valueText.length > 0 && [self.labelText isEqualToString:self.valueText]) return nil;
    return self.labelText;
}

- (NSString *)accessibilityTitle {
    if ((self.roleRaw == UI_A11Y_ROLE_BUTTON || self.roleRaw == UI_A11Y_ROLE_MENU_ITEM || role_is_choice(self.roleRaw)) &&
        self.labelText.length > 0) {
        return self.labelText;
    }
    return nil;
}

- (id)accessibilityValue {
    // A check box value is always an explicit NSNumber: 0 = off, 1 = on, 2 = mixed.
    if (role_is_choice(self.roleRaw)) {
        if ((self.flagsRaw & UI_A11Y_FLAG_CHECKED) != 0u) return @1;
        if (self.roleRaw == UI_A11Y_ROLE_TAB && (self.flagsRaw & UI_A11Y_FLAG_SELECTED) != 0u) return @1;
        if ([self.valueText isEqualToString:@"mixed"]) return @2;
        return @0;
    }
    if (self.valueText.length > 0) {
        if (self.roleRaw == UI_A11Y_ROLE_BUTTON && [self.valueText isEqualToString:self.labelText]) {
            return (self.flagsRaw & UI_A11Y_FLAG_CHECKED) != 0u ? @1 : nil;
        }
        return self.valueText;
    }
    if (role_is_text(self.roleRaw)) {
        return self.labelText.length > 0 ? self.labelText : nil;
    }
    if ((self.flagsRaw & UI_A11Y_FLAG_CHECKED) != 0u) return @1;
    return nil;
}

// The OS may retain a removed object across a later reuse of the same id.
- (void)invalidateElement:(uint8_t)role {
    self.goneRole = role;
    self.store = nil;
}

- (BOOL)isAccessibilityEnabled {
    return (self.flagsRaw & UI_A11Y_FLAG_DISABLED) == 0u;
}

- (BOOL)isAccessibilitySelected {
    return (self.flagsRaw & UI_A11Y_FLAG_SELECTED) != 0u;
}

- (BOOL)isAccessibilityExpanded {
    return (self.flagsRaw & UI_A11Y_FLAG_EXPANDED) != 0u;
}

- (BOOL)isAccessibilityDisclosed {
    return self.isAccessibilityExpanded;
}

- (BOOL)isAccessibilityFocused {
    UiA11yStore *st = self.store;
    return st != nil && st.focusId == self.nodeId && self.nodeId != 0uLL;
}

- (NSInteger)accessibilityNumberOfCharacters {
    return (NSInteger)self.valueText.length;
}

- (NSRange)accessibilitySelectedTextRange {
    NSView *view = self.store.hostView;
    if (self.roleRaw != UI_A11Y_ROLE_TEXT_FIELD || !self.isAccessibilityFocused ||
        ![view conformsToProtocol:@protocol(NSTextInputClient)]) return NSMakeRange(NSNotFound, 0);
    NSRange r = [(id<NSTextInputClient>)view selectedRange];
    // The host value excludes a marked, provisional replacement.
    if (r.location > self.valueText.length) return NSMakeRange(NSNotFound, 0);
    return NSMakeRange(r.location, MIN(r.length, self.valueText.length - r.location));
}

- (NSString *)accessibilitySelectedText {
    NSRange r = [self accessibilitySelectedTextRange];
    return r.location == NSNotFound ? nil : [self.valueText substringWithRange:r];
}

- (void)setAccessibilityFocused:(BOOL)focused {
    if (!focused) return;
    UiA11yStore *st = self.store;
    if (st) [st emitAction:UI_A11Y_ACT_FOCUS nodeId:self.nodeId];
}

- (NSInteger)accessibilityIndex {
    return self.posInSet > 0u ? (NSInteger)(self.posInSet - 1u) : 0;
}

- (NSInteger)accessibilityRowCount {
    UiA11yStore *st = self.store;
    const A11yRec *r = a11y_rec(st, self.nodeId);
    if (!r || r->role != UI_A11Y_ROLE_LIST) return 0;
    uint32_t n = a11y_kid_count(st, r);
    for (uint32_t i = 0u; i < n; i++) {
        uint32_t set = st->_recs[st->_links[r->kids_at + i]].set;
        if (set > 0u) return (NSInteger)set;
    }
    return (NSInteger)n;
}

- (id)accessibilityParent {
    UiA11yStore *st = self.store;
    const A11yRec *r = a11y_rec(st, self.nodeId);
    if (!r) return nil;
    st->_asked = true;
    // Linking breaks a cycle, so the way up always ends.
    if (st->_links_stale) a11y_link(st);
    uint32_t up = r->parent != r->id ? a11y_find(st, r->parent) : A11Y_NONE;
    return up != A11Y_NONE ? (id)a11y_element(st, up) : (id)st.hostView;
}

- (NSArray *)accessibilityChildren {
    UiA11yStore *st = self.store;
    const A11yRec *r = a11y_rec(st, self.nodeId);
    if (!r) return @[];
    st->_asked = true;
    uint32_t n = a11y_kid_count(st, r);
    return a11y_elements(st, r->kids_at, n);
}

- (NSRect)accessibilityFrame {
    UiA11yStore *st = self.store;
    const A11yRec *r = a11y_rec(st, self.nodeId);
    return r ? [st screenFrameForRec:r] : NSZeroRect;
}

- (BOOL)accessibilityPerformPress {
    if ((self.flagsRaw & UI_A11Y_FLAG_DISABLED) != 0u) return NO;
    UiA11yStore *st = self.store;
    if (!st) return NO;
    [st emitAction:self.roleRaw == UI_A11Y_ROLE_TEXT_FIELD ? UI_A11Y_ACT_FOCUS : UI_A11Y_ACT_PRESS nodeId:self.nodeId];
    return YES;
}

- (id)accessibilityHitTest:(NSPoint)point {
    NSArray<UiA11yElement *> *kids = [self accessibilityChildren];
    for (NSInteger i = (NSInteger)kids.count - 1; i >= 0; i--) {
        id hit = [kids[(NSUInteger)i] accessibilityHitTest:point];
        if (hit) return hit;
    }
    return NSPointInRect(point, [self accessibilityFrame]) ? self : nil;
}

@end

static UiA11yElement *a11y_element(UiA11yStore *st, uint32_t slot) {
    A11yRec *r = &st->_recs[slot];
    if (!r->element) r->element = (void *)CFBridgingRetain([[UiA11yElement alloc] initWithNodeId:r->id store:st]);
    return (__bridge UiA11yElement *)r->element;
}

// Takes a node's element from whoever still holds it.
static void a11y_let_go(A11yRec *r) {
    if (!r->element) return;
    UiA11yElement *el = (UiA11yElement *)CFBridgingRelease(r->element);
    r->element = NULL;
    [el invalidateElement:r->role];
}

// Says whose child each node is, in the order declared. A chain of parents that comes back to
// itself is cut where it closes; a parent nobody has declared yet leaves its child a root.
static void a11y_link(UiA11yStore *st) {
    A11yRec *recs = st->_recs;
    uint32_t n = st->_order_n;
    st->_links_stale = false;
    for (uint32_t i = 0u; i < n; i++) {
        A11yRec *r = &recs[st->_order[i]];
        r->visit = 0u;
        r->kids_n = 0u;
    }
    for (uint32_t i = 0u; i < n; i++) {
        // 0 not seen, 1 on this way up, 2 known to end.
        uint32_t slot = st->_order[i];
        while (slot != A11Y_NONE && recs[slot].visit == 0u) {
            recs[slot].visit = 1u;
            slot = a11y_find(st, recs[slot].parent);
        }
        uint32_t shut = slot != A11Y_NONE && recs[slot].visit == 1u ? slot : A11Y_NONE;
        for (slot = st->_order[i]; slot != A11Y_NONE && recs[slot].visit == 1u; slot = a11y_find(st, recs[slot].parent)) {
            recs[slot].visit = 2u;
        }
        if (shut != A11Y_NONE) recs[shut].parent = 0uLL;
    }
    for (uint32_t i = 0u; i < n; i++) {
        uint32_t up = a11y_find(st, recs[st->_order[i]].parent);
        if (up != A11Y_NONE) recs[up].kids_n++;
    }
    uint32_t at = 0u;
    for (uint32_t i = 0u; i < n; i++) {
        A11yRec *r = &recs[st->_order[i]];
        r->kids_at = at;
        at += r->kids_n;
        r->kids_n = 0u;
    }
    st->_roots_at = at;
    st->_roots_n = 0u;
    for (uint32_t i = 0u; i < n; i++) {
        uint32_t slot = st->_order[i], up = a11y_find(st, recs[slot].parent);
        if (up == A11Y_NONE) st->_links[at + st->_roots_n++] = slot;
        else st->_links[recs[up].kids_at + recs[up].kids_n++] = slot;
    }
}

@implementation UiA11yStore

- (instancetype)initWithView:(NSView *)view cb:(UiA11yActionCb)cb ctx:(void *)ctx {
    self = [super init];
    if (self) {
        _hostView = view;
        _actionCb = cb;
        _actionCtx = ctx;
        _uiScale = 1.0f;
    }
    return self;
}

- (void)dealloc {
    for (uint32_t i = 0u; i < _order_n; i++) {
        A11yRec *r = &_recs[_order[i]];
        a11y_let_go(r);
        free(r->text);
    }
    free(_recs);
    free(_freed);
    free(_table);
    free(_order);
    free(_links);
}

- (NSRect)viewFrameForRec:(const A11yRec *)r {
    double ax = isfinite(r->x) ? (double)r->x : 0.0;
    double ay = isfinite(r->y) ? (double)r->y : 0.0;
    const A11yRec *up = r;
    for (uint32_t depth = 0u; depth < A11Y_MAX_PARENT_DEPTH; depth++) {
        const A11yRec *p = a11y_rec(self, up->parent);
        if (!p || p == r) break;
        if (isfinite(p->x)) ax += (double)p->x;
        if (isfinite(p->y)) ay += (double)p->y;
        up = p;
    }
    double rw = (isfinite(r->w) && r->w > 0.0f) ? (double)r->w : 0.0;
    double rh = (isfinite(r->h) && r->h > 0.0f) ? (double)r->h : 0.0;
    double sc = (isfinite(self.uiScale) && self.uiScale > 0.0f) ? (double)self.uiScale : 1.0;
    return NSMakeRect(ax * sc, ay * sc, rw * sc, rh * sc);
}

- (NSRect)screenFrameForRec:(const A11yRec *)r {
    NSRect vr = [self viewFrameForRec:r];
    NSView *view = self.hostView;
    if (!view || !view.window) return vr;
    NSRect wr = [view convertRect:vr toView:nil];
    return [view.window convertRectToScreen:wr];
}

- (void)emitAction:(uint32_t)action nodeId:(uint64_t)nodeId {
    if (self.actionCb && nodeId != 0uLL) {
        self.actionCb(self.actionCtx, action, nodeId);
    }
}

@end

struct UiMacA11y {
    // Retained UiA11yStore via CFBridgingRetain so no ARC strong pointers sit inside calloc memory.
    void         *store_ref;
    atomic_bool   cursor_override;
    bool          cursor_scale_dirty;
    UiCursorRect *cursor_rects;
    size_t        cursor_rect_count;
    size_t        cursor_rect_cap;
};

static inline UiA11yStore *store_of(UiMacA11y *a) {
    return (a && a->store_ref) ? (__bridge UiA11yStore *)a->store_ref : nil;
}

static inline int32_t clamp_round_pt(double v) {
    if (!isfinite(v)) return 0;
    if (v <= -1.0e9) return -1000000000;
    if (v >= 1.0e9) return 1000000000;
    return (int32_t)llround(v);
}

static bool quantize_cursor_rect(NSRect rect, NSRect visible, UiCursorRect *out) {
    NSRect inter = NSIntersectionRect(rect, visible);
    if (NSIsEmptyRect(inter)) return false;
    double r_left = (double)inter.origin.x;
    double r_top = (double)inter.origin.y;
    double r_right = r_left + (double)inter.size.width;
    double r_bottom = r_top + (double)inter.size.height;
    if (!isfinite(r_left) || !isfinite(r_top) || !isfinite(r_right) || !isfinite(r_bottom)) return false;
    int32_t q_left = clamp_round_pt(r_left);
    int32_t q_top = clamp_round_pt(r_top);
    int32_t q_right = clamp_round_pt(r_right);
    int32_t q_bottom = clamp_round_pt(r_bottom);
    if (q_right <= q_left || q_bottom <= q_top) return false;
    out->x = q_left;
    out->y = q_top;
    out->w = q_right - q_left;
    out->h = q_bottom - q_top;
    return true;
}

static int cmp_cursor_rect(const void *pa, const void *pb) {
    const UiCursorRect *ra = (const UiCursorRect *)pa;
    const UiCursorRect *rb = (const UiCursorRect *)pb;
    if (ra->y != rb->y) return ra->y < rb->y ? -1 : 1;
    if (ra->x != rb->x) return ra->x < rb->x ? -1 : 1;
    if (ra->h != rb->h) return ra->h < rb->h ? -1 : 1;
    if (ra->w != rb->w) return ra->w < rb->w ? -1 : 1;
    return 0;
}

// Recomputes the canonical quantized set of visible enabled text-field cursor rects in view
// coordinates. Returns true when the set changed relative to the last stored snapshot.
static bool store_cursor_rects(UiMacA11y *a, UiA11yStore *st, NSView *view, bool apply_to_view) {
    NSUInteger max_n = st->_fields;
    UiCursorRect stack_buf[16];
    UiCursorRect *heap_buf = NULL;
    UiCursorRect *buf = stack_buf;
    if (max_n > 16u) {
        if ((size_t)max_n > SIZE_MAX / sizeof(UiCursorRect)) return false;
        heap_buf = malloc((size_t)max_n * sizeof(UiCursorRect));
        if (!heap_buf) return false;
        buf = heap_buf;
    }
    size_t count = 0u;
    NSRect visible = view.visibleRect;
    if (max_n > 0u && !NSIsEmptyRect(visible)) {
        for (uint32_t i = 0u; i < st->_order_n && count < max_n; i++) {
            const A11yRec *r = &st->_recs[st->_order[i]];
            if (r->role != UI_A11Y_ROLE_TEXT_FIELD || (r->flags & UI_A11Y_FLAG_DISABLED) != 0u) continue;
            UiCursorRect q;
            if (quantize_cursor_rect([st viewFrameForRec:r], visible, &q)) {
                buf[count++] = q;
            }
        }
    }
    if (count > 1u) {
        qsort(buf, count, sizeof(UiCursorRect), cmp_cursor_rect);
        size_t uniq = 1u;
        for (size_t i = 1u; i < count; i++) {
            if (memcmp(&buf[uniq - 1u], &buf[i], sizeof(UiCursorRect)) != 0) {
                buf[uniq++] = buf[i];
            }
        }
        count = uniq;
    }
    bool changed = (count != a->cursor_rect_count) ||
        (count > 0u && memcmp(buf, a->cursor_rects, count * sizeof(UiCursorRect)) != 0);
    if (changed) {
        if (count > a->cursor_rect_cap) {
            UiCursorRect *grown = realloc(a->cursor_rects, count * sizeof(UiCursorRect));
            if (grown) {
                a->cursor_rects = grown;
                a->cursor_rect_cap = count;
            } else {
                a->cursor_rect_count = 0u;
            }
        }
        if (count <= a->cursor_rect_cap) {
            if (count > 0u) memcpy(a->cursor_rects, buf, count * sizeof(UiCursorRect));
            a->cursor_rect_count = count;
        }
    }
    a->cursor_scale_dirty = false;
    if (apply_to_view) {
        for (size_t i = 0u; i < count; i++) {
            NSRect r = NSMakeRect((CGFloat)buf[i].x, (CGFloat)buf[i].y, (CGFloat)buf[i].w, (CGFloat)buf[i].h);
            [view addCursorRect:r cursor:NSCursor.IBeamCursor];
        }
    }
    free(heap_buf);
    return changed;
}

UiMacA11y *ui_mac_a11y_create(void *ns_view_or_null, UiA11yActionCb cb, void *ctx) {
    UiMacA11y *a = calloc(1, sizeof(UiMacA11y));
    if (!a) return NULL;
    @autoreleasepool {
        NSView *view = ns_view_or_null ? (__bridge NSView *)ns_view_or_null : nil;
        UiA11yStore *st = [[UiA11yStore alloc] initWithView:view cb:cb ctx:ctx];
        a->store_ref = (void *)CFBridgingRetain(st);
    }
    return a;
}

void ui_mac_a11y_set_ui_scale(UiMacA11y *a, float ui_scale) {
    UiA11yStore *st = store_of(a);
    if (!st || !isfinite(ui_scale) || !(ui_scale > 0.0f)) return;
    if (st.uiScale != ui_scale) {
        st.uiScale = ui_scale;
        a->cursor_scale_dirty = true;
    }
}

// Keeps a node's words, label then value; none when there's no memory for them.
static void a11y_keep_text(A11yRec *r, const uint8_t *label, uint32_t label_len, const uint8_t *value, uint32_t value_len) {
    uint64_t need = (uint64_t)label_len + value_len;
    if (need > r->text_cap) {
        uint8_t *grown = need <= UINT32_MAX ? realloc(r->text, (size_t)need) : NULL;
        if (!grown) { r->label_len = r->value_len = 0u; return; }
        r->text = grown;
        r->text_cap = (uint32_t)need;
    }
    if (label_len) memcpy(r->text, label, label_len);
    if (value_len) memcpy(r->text + label_len, value, value_len);
    r->label_len = label_len;
    r->value_len = value_len;
}

static const uint8_t *a11y_words(const uint8_t *bytes, uint64_t total, uint32_t at, uint32_t *len) {
    if (!bytes || *len == 0u || (uint64_t)at > total || (uint64_t)*len > total - at) { *len = 0u; return NULL; }
    return bytes + at;
}

static bool a11y_same_words(const uint8_t *was, uint32_t was_len, const uint8_t *now, uint32_t now_len) {
    return was_len == now_len && (now_len == 0u || memcmp(was, now, now_len) == 0);
}

// An update names every node it brings or changes in the order declared, beside at least the node
// each new one goes before, or names all of them when the ones there changed places.
static bool a11y_reorder(UiA11yStore *st, const UiA11yNode *nodes, uint64_t node_count, uint64_t seq,
                         uint32_t distinct, bool has_new, bool existing, bool full) {
    A11yRec *recs = st->_recs;
    uint32_t n = st->_order_n;
    if (!existing && !full) return true;
    uint32_t *next = malloc((size_t)(n ? n : 1u) * 2u * sizeof(uint32_t));
    if (!next) return false;
    uint32_t *aside = next + n;
    if (distinct == n && full) {
        uint64_t turn = ++st.updateSeq;
        uint32_t out = 0u;
        for (uint64_t i = 0; i < node_count; i++) {
            uint32_t slot = a11y_find(st, nodes[i].id);
            if (slot == A11Y_NONE || recs[slot].seen == turn) continue;
            recs[slot].seen = turn;
            recs[slot].at = out;
            next[out++] = slot;
        }
        memcpy(st->_order, next, (size_t)out * sizeof(uint32_t));
        free(next);
        return true;
    }
    if (existing) {
        // The ones named trade places among themselves; the rest stay where they are.
        uint32_t places = 0u;
        for (uint32_t i = 0u; i < n; i++) {
            const A11yRec *r = &recs[st->_order[i]];
            if (r->seen == seq && r->added != seq) aside[places++] = i;
        }
        uint64_t turn = ++st.updateSeq;
        uint32_t out = 0u;
        for (uint64_t i = 0; i < node_count && out < places; i++) {
            uint32_t slot = a11y_find(st, nodes[i].id);
            if (slot == A11Y_NONE || recs[slot].added == seq || recs[slot].seen == turn) continue;
            recs[slot].seen = turn;
            recs[slot].at = aside[out];
            st->_order[aside[out++]] = slot;
        }
    }
    if (has_new && full) {
        // Each new one goes before the first one named after it that was there.
        for (uint32_t i = 0u; i < n; i++) recs[st->_order[i]].kids_n = 0u;
        uint64_t turn = ++st.updateSeq;
        uint32_t held = 0u, from = 0u;
        for (uint64_t i = 0; i < node_count; i++) {
            uint32_t slot = a11y_find(st, nodes[i].id);
            if (slot == A11Y_NONE || recs[slot].seen == turn) continue;
            recs[slot].seen = turn;
            if (recs[slot].added == seq) { aside[held++] = slot; continue; }
            recs[slot].kids_at = from;
            recs[slot].kids_n = held - from;
            from = held;
        }
        uint32_t out = 0u;
        for (uint32_t i = 0u; i < n; i++) {
            uint32_t slot = st->_order[i];
            if (recs[slot].added == seq) continue;
            for (uint32_t k = 0u; k < recs[slot].kids_n; k++) next[out++] = aside[recs[slot].kids_at + k];
            next[out++] = slot;
        }
        for (uint32_t k = from; k < held; k++) next[out++] = aside[k];
        for (uint32_t i = 0u; i < out; i++) recs[next[i]].at = i;
        memcpy(st->_order, next, (size_t)out * sizeof(uint32_t));
    }
    free(next);
    return true;
}

bool ui_mac_a11y_update(
    UiMacA11y *a,
    const UiA11yNode *nodes, uint64_t node_count,
    const uint64_t *removed, uint64_t removed_count,
    const uint8_t *text_bytes, uint64_t text_len,
    uint64_t focus_id, bool focus_changed
) {
    UiA11yStore *st = store_of(a);
    if (!st) return false;
    if (node_count > 0 && !nodes) return false;
    if (removed_count > 0 && !removed) return false;
    if (!a11y_reserve(st, node_count)) return false;
    @autoreleasepool {
        uint64_t prev_focus = st.focusId;
        const A11yRec *prev_rec = a11y_rec(st, prev_focus);
        uint64_t prev_added = prev_rec ? prev_rec->added : 0uLL;
        bool structure_changed = false;
        bool bounds_changed = false;
        bool field_bounds_changed = false;
        bool ancestor_geometry_changed = false;
        uint32_t first_gone = A11Y_NONE;
        for (uint64_t i = 0; i < removed_count; i++) {
            uint32_t slot = a11y_find(st, removed[i]);
            if (st.focusId == removed[i]) st.focusId = 0uLL;
            if (slot == A11Y_NONE) continue;
            A11yRec *r = &st->_recs[slot];
            if (r->role == UI_A11Y_ROLE_TEXT_FIELD) {
                field_bounds_changed = true;
                st->_fields--;
            } else {
                ancestor_geometry_changed = true;
            }
            if (r->at < first_gone) first_gone = r->at;
            st->_order[r->at] = A11Y_NONE;
            a11y_table_drop(st, r->id);
            a11y_let_go(r);
            free(r->text);
            r->text = NULL;
            r->id = 0uLL;
            st->_freed[st->_freed_n++] = slot;
            structure_changed = true;
        }
        if (first_gone != A11Y_NONE) {
            uint32_t out = first_gone;
            for (uint32_t i = first_gone; i < st->_order_n; i++) {
                if (st->_order[i] == A11Y_NONE) continue;
                st->_recs[st->_order[i]].at = out;
                st->_order[out++] = st->_order[i];
            }
            st->_order_n = out;
        }

        NSView *view = st.hostView;
        // Nobody can be told of a change in what nobody has asked about; the focus is told of always.
        bool tell = view && st->_asked;
        NSMutableArray<UiA11yElement *> *title_changed_els = nil;
        NSMutableArray<UiA11yElement *> *value_changed_els = nil;
        uint64_t seq = ++st.updateSeq;
        uint32_t distinct_count = 0u;
        bool has_new = false;
        bool existing_reordered = false;
        bool full_reordered = false;
        uint32_t prev_existing = A11Y_NONE;
        uint32_t prev_any = A11Y_NONE;

        for (uint64_t i = 0; i < node_count; i++) {
            const UiA11yNode *n = &nodes[i];
            if (n->id == 0uLL) continue;
            uint32_t slot = a11y_find(st, n->id);
            bool is_new = slot == A11Y_NONE;
            if (is_new) {
                has_new = true;
                slot = st->_freed_n ? st->_freed[--st->_freed_n] : st->_slots++;
                st->_recs[slot] = (A11yRec){ .id = n->id, .added = seq, .at = st->_order_n };
                a11y_table_put(st, slot);
                st->_order[st->_order_n++] = slot;
            }
            A11yRec *r = &st->_recs[slot];
            bool moved_parent = r->parent != n->parent;
            bool moved = r->x != n->x || r->y != n->y;
            bool sized = r->w != n->w || r->h != n->h;
            if (is_new || moved_parent) structure_changed = true;
            if (r->seen != seq) {
                r->seen = seq;
                distinct_count++;
                if (!is_new) {
                    if (prev_existing != A11Y_NONE && r->at < prev_existing) existing_reordered = true;
                    prev_existing = r->at;
                }
                if (prev_any != A11Y_NONE && r->at < prev_any) full_reordered = true;
                prev_any = r->at;
            }
            uint32_t label_len = n->label_len, value_len = n->value_len;
            const uint8_t *label = a11y_words(text_bytes, text_len, n->label_at, &label_len);
            const uint8_t *value = a11y_words(text_bytes, text_len, n->value_at, &value_len);
            bool label_diff = !a11y_same_words(r->text, r->label_len, label, label_len);
            bool value_diff = !a11y_same_words(r->text + r->label_len, r->value_len, value, value_len);
            if (!is_new) {
                if (moved || sized || r->role != n->role) bounds_changed = true;
                if (tell) {
                    uint8_t said = UI_A11Y_FLAG_CHECKED | (n->role == UI_A11Y_ROLE_TAB ? UI_A11Y_FLAG_SELECTED : 0u);
                    bool checked_diff = ((r->flags ^ n->flags) & said) != 0u;
                    if ((n->role == UI_A11Y_ROLE_BUTTON || role_is_choice(n->role)) && label_diff) {
                        if (!title_changed_els) title_changed_els = [NSMutableArray array];
                        [title_changed_els addObject:a11y_element(st, slot)];
                    }
                    bool static_text_diff = role_is_text(n->role) && label_diff && value_len == 0u;
                    if (value_diff || checked_diff || static_text_diff) {
                        if (!value_changed_els) value_changed_els = [NSMutableArray array];
                        [value_changed_els addObject:a11y_element(st, slot)];
                    }
                }
            }
            bool was_field = !is_new && r->role == UI_A11Y_ROLE_TEXT_FIELD;
            bool is_field = n->role == UI_A11Y_ROLE_TEXT_FIELD;
            if (was_field || is_field) {
                bool disabled_diff = !is_new && ((r->flags ^ n->flags) & UI_A11Y_FLAG_DISABLED) != 0u;
                if (is_new || was_field != is_field || disabled_diff || moved_parent || moved || sized) {
                    field_bounds_changed = true;
                }
                if (is_field && !was_field) st->_fields++;
                else if (!is_field && was_field) st->_fields--;
            } else if (is_new || moved_parent || moved) {
                ancestor_geometry_changed = true;
            }
            r->parent = n->parent;
            r->role = n->role;
            r->flags = n->flags;
            r->x = n->x;
            r->y = n->y;
            r->w = n->w;
            r->h = n->h;
            r->pos = n->pos_in_set;
            r->set = n->set_size;
            if (label_diff || value_diff) a11y_keep_text(r, label, label_len, value, value_len);
        }

        if (existing_reordered || full_reordered) {
            (void)a11y_reorder(st, nodes, node_count, seq, distinct_count, has_new, existing_reordered, full_reordered);
            structure_changed = true;
        }
        if (structure_changed) st->_links_stale = true;

        if (!view || !view.window) {
            a->cursor_rect_count = 0u;
        } else if (!atomic_load_explicit(&a->cursor_override, memory_order_acquire) &&
                   (field_bounds_changed || a->cursor_scale_dirty ||
                    (ancestor_geometry_changed && st->_fields > 0u))) {
            if (store_cursor_rects(a, st, view, false)) {
                [view.window invalidateCursorRectsForView:view];
            }
        }

        uint64_t next_focus = st.focusId;
        if (focus_changed) next_focus = a11y_rec(st, focus_id) ? focus_id : 0uLL;
        st.focusId = next_focus;
        uint32_t focus_slot = a11y_find(st, next_focus);
        uint64_t next_added = focus_slot == A11Y_NONE ? 0uLL : st->_recs[focus_slot].added;

        if (tell && (structure_changed || bounds_changed)) {
            NSAccessibilityPostNotification(view, NSAccessibilityLayoutChangedNotification);
        }
        for (UiA11yElement *tel in title_changed_els) {
            NSAccessibilityPostNotification(tel, NSAccessibilityTitleChangedNotification);
        }
        for (UiA11yElement *vel in value_changed_els) {
            NSAccessibilityPostNotification(vel, NSAccessibilityValueChangedNotification);
        }
        if (view && (next_focus != prev_focus || next_added != prev_added)) {
            id target = focus_slot == A11Y_NONE ? (id)view : (id)a11y_element(st, focus_slot);
            NSAccessibilityPostNotification(target, NSAccessibilityFocusedUIElementChangedNotification);
        }
    }
    return true;
}

bool ui_mac_a11y_announce(UiMacA11y *a, const uint8_t *text, uint64_t text_len, bool polite) {
    UiA11yStore *st = store_of(a);
    if (!st || !text || text_len == 0u) return false;
    bool posted = false;
    @autoreleasepool {
        uint32_t clamped = text_len > UINT32_MAX ? UINT32_MAX : (uint32_t)text_len;
        NSString *msg = utf8_slice(text, text_len, 0u, clamped);
        if (msg.length == 0) return false;
        NSView *view = st.hostView;
        if (view && view.window) {
            NSAccessibilityPriorityLevel prio = polite
                ? NSAccessibilityPriorityMedium
                : NSAccessibilityPriorityHigh;
            NSDictionary *info = @{
                NSAccessibilityAnnouncementKey: msg,
                NSAccessibilityPriorityKey: @(prio),
            };
            NSAccessibilityPostNotificationWithUserInfo(
                view.window,
                NSAccessibilityAnnouncementRequestedNotification,
                info
            );
            posted = true;
        }
    }
    return posted;
}

// Cursor rects follow the same committed bounds as accessibility hit testing.
// No global NSCursor changes, even during a modal tracking loop.
void ui_mac_a11y_reset_cursor_rects(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    NSView *view = st.hostView;
    if (!view || !view.window) return;
    (void)store_cursor_rects(a, st, view, true);
}

void ui_mac_a11y_set_cursor_override(UiMacA11y *a, bool active) {
    if (!a) return;
    atomic_store_explicit(&a->cursor_override, active, memory_order_release);
}

void ui_mac_a11y_sync_cursor_rects(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    if (!st) return;
    NSView *view = st.hostView;
    if (!view || !view.window) {
        a->cursor_rect_count = 0u;
        return;
    }
    (void)store_cursor_rects(a, st, view, false);
}

void *ui_mac_a11y_root_children(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    if (!st) return NULL;
    st->_asked = true;
    if (st->_links_stale) a11y_link(st);
    st.lastRoots = a11y_elements(st, st->_roots_at, st->_roots_n);
    return (__bridge void *)st.lastRoots;
}

void *ui_mac_a11y_focused_element(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    if (!st) return NULL;
    st->_asked = true;
    uint32_t slot = a11y_find(st, st.focusId);
    return slot == A11Y_NONE ? NULL : (__bridge void *)a11y_element(st, slot);
}

void *ui_mac_a11y_hit_test(UiMacA11y *a, float screen_x, float screen_y) {
    NSArray<UiA11yElement *> *roots = (__bridge NSArray *)ui_mac_a11y_root_children(a);
    NSPoint pt = NSMakePoint((CGFloat)screen_x, (CGFloat)screen_y);
    for (NSInteger i = (NSInteger)roots.count - 1; i >= 0; i--) {
        id hit = [roots[(NSUInteger)i] accessibilityHitTest:pt];
        if (hit) return (__bridge void *)hit;
    }
    return NULL;
}

uint64_t ui_mac_a11y_node_count(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    return st ? (uint64_t)st->_order_n : 0uLL;
}

uint64_t ui_mac_a11y_element_count(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    uint64_t n = 0uLL;
    for (uint32_t i = 0u; st && i < st->_order_n; i++) if (st->_recs[st->_order[i]].element) n++;
    return n;
}

void ui_mac_a11y_detach(UiMacA11y *a) {
    UiA11yStore *st = store_of(a);
    if (!st) return;
    st.hostView = nil;
    st.actionCb = NULL;
    st.actionCtx = NULL;
    a->cursor_rect_count = 0u;
}

void ui_mac_a11y_destroy(UiMacA11y *a) {
    if (!a) return;
    @autoreleasepool {
        if (a->store_ref) {
            UiA11yStore *st = (UiA11yStore *)CFBridgingRelease(a->store_ref);
            a->store_ref = NULL;
            st.hostView = nil;
            st.actionCb = NULL;
            st.actionCtx = NULL;
            for (uint32_t i = 0u; i < st->_order_n; i++) a11y_let_go(&st->_recs[st->_order[i]]);
        }
    }
    free(a->cursor_rects);
    free(a);
}
