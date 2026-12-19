use super::*;

pub(super) const HEAD_HEIGHT: f32 = 28.0;
pub(super) const ITEM_HEIGHT: f32 = 26.0;

pub(super) fn mark(p: &Pal, file: &FileDiff, lines: &[usize]) -> Option<El> {
    if lines.is_empty() {
        return None;
    }
    let mut tip = Tip::new("Exported changes");
    for &l in lines.iter().take(8) {
        tip = tip.row(file.lines[l].text.trim());
    }
    if lines.len() > 8 {
        tip = tip.row(format!("and {} more", lines.len() - 8));
    }
    // Plain words, as the row's other notes are (`entry_note`), in the one column they share.
    let mark = row().key("exports-mark").center_y().h(18.0).a11y_hidden().child(super::entry_note(p, format!("{} exported", lines.len())));
    Some(tip.for_pointer(mark))
}

pub(super) fn expanded(s: &App, item: &MergeRequest, files: &[FileDiff]) -> Vec<usize> {
    if s.expanded_exports.is_empty() {
        return Vec::new();
    }
    files.iter().enumerate().filter_map(|(f, file)| s.expanded_exports.contains(&s.fold_key(&item.id, &file.id())).then_some(f)).collect()
}

pub(super) fn disclosure(s: &App, p: &Pal, page: &Page, f: usize) -> El {
    let lines = crate::data::exports::by_file(&page.files);
    let n = lines[f].len();
    let label = format!("{n} exported {} changed", if n == 1 { "item" } else { "items" });
    let key = s.fold_key(&page.item.id, &page.files[f].id());
    let open = s.expanded_exports.contains(&key);
    let (head, _) = guide::disclosure(p, label, format!("exports-{f}"), open)
        .on_toggle_tx(move |s: &mut App, tx: &mut Tx| {
            tx.instant();
            if !s.expanded_exports.remove(&key) {
                s.expanded_exports.insert(key.clone());
            }
        })
        .build_parts(&page.look.k);
    let head = reach_within(p, head)
        .h(HEAD_HEIGHT)
        .ml(-2.5)
        .help("Changed lines beginning with pub in Rust or export in JavaScript and TypeScript. A declaration edited in place can appear on both sides.");
    let surface = guide::annotation_surface(p).role("group");
    if guide::local_tools(s, &page.item)
        && let Some((notes, list)) = guide::annotation_parts(s, p, page, f)
    {
        return surface.child(row().w_full().gap(12.0).child(head.w(180.0).shrink().min_w(0.0)).child(notes.grow(1.0).shrink().min_w(0.0))).children(list);
    }
    surface.child(head)
}

pub(super) fn item(p: &Pal, page: &Page, f: usize, l: usize) -> El {
    let id = page.item.id.clone();
    let files = page.files.clone();
    let line = &files[f].lines[l];
    let (number, side, sign, ink) = if line.kind == LineKind::Added { (line.new_number, "new", "+", p.green) } else { (line.old_number, "old", "−", p.red) };
    let number = number.map(|n| n.to_string()).unwrap_or_default();
    let title = line.text.trim().to_owned();
    let link = row()
        .key(format!("export-jump-{f}-{l}"))
        .role("button")
        .label(format!("{title}, jump to {side} line {number}"))
        .w_full()
        .h(ITEM_HEIGHT)
        .gap(8.0)
        .pl(12.0)
        .pr(4.0)
        .center_y()
        .radius(5.0)
        .hover(p.hover)
        // As a gutter says it: the line's number in quiet ink in its own column, then its sign.
        .child(
            row()
                .w(7.0 * page.code.digits[f] as f32)
                .justify_end()
                .a11y_hidden()
                .child(text(number.clone()).font(mono(11.0, 400.0).features("'tnum' 1")).color(p.secondary).single_line()),
        )
        .child(el().w(8.0).a11y_hidden().child(text(sign).font(mono(12.0, 400.0)).color(ink).single_line()))
        .child(text(title.clone()).font(mono(12.0, 400.0)).color(p.text).single_line().truncate().shrink().min_w(0.0).help_when_truncated(title))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if s.store.selected_id.as_ref() == Some(&id)
                && s.store.review_files(&id).and_then(Loadable::value).is_some_and(|current| Rc::ptr_eq(current, &files))
            {
                open_diff_line(s, tx, &id, &files, f, l);
            }
        });
    guide::annotation_surface(p).child(reach_within(p, link))
}
