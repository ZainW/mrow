use super::*;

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
    let mark = row()
        .key("exports-mark")
        .center_y()
        .px(5.0)
        .h(18.0)
        .radius(4.0)
        .fill(p.paper)
        .border(1.0, p.line)
        .a11y_hidden()
        .child(text(format!("{} exported", lines.len())).font(ui(11.0, MEDIUM).features("'tnum' 1")).color(p.secondary).single_line());
    Some(tip.for_pointer(mark))
}
