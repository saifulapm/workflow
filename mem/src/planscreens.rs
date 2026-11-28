//! The stored-plan rule that each screen a UI plan names has an artifact.
//!
//! A screen with no artifact is a screen built from words alone. The matching
//! is by hand: this crate has no regex dependency.

/// The screen count and the artifact link count, when the plan has a
/// `Screens:` line naming more screens than its `Artifacts:` line links.
pub fn unlinked_screens(text: &str) -> Option<(usize, usize)> {
    let screens = text
        .lines()
        .find_map(|l| l.strip_prefix("Screens:"))
        .map(count_items)?;
    let links = text
        .lines()
        .find(|l| l.starts_with("Artifacts:"))
        .map_or(0, |l| l.matches("](").count());
    (links < screens).then_some((screens, links))
}

/// Comma-separated items, where a comma inside parentheses does not split and
/// an empty item does not count.
fn count_items(list: &str) -> usize {
    let mut depth = 0usize;
    let mut count = 0;
    let mut item_has_text = false;
    for c in list.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                count += usize::from(item_has_text);
                item_has_text = false;
                continue;
            }
            _ => {}
        }
        item_has_text |= !c.is_whitespace();
    }
    count + usize::from(item_has_text)
}
