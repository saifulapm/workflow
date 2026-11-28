//! The stored-plan rule that each screen a UI plan names has an artifact.
//!
//! A screen with no artifact is a screen built from words alone. A link is
//! paired with a screen by its text, which starts with the screen's name, so
//! the board's link or a second link for one screen never stands in for
//! another screen's. The matching is by hand: this crate has no regex
//! dependency.

/// The first screen on the plan's `Screens:` line that no link on its
/// `Artifacts:` line names, if there is one.
pub fn unlinked_screen(text: &str) -> Option<String> {
    let screens = text
        .lines()
        .find_map(|l| l.strip_prefix("Screens:"))
        .map(screen_names)?;
    let links = text
        .lines()
        .find_map(|l| l.strip_prefix("Artifacts:"))
        .map(link_texts)
        .unwrap_or_default();
    screens
        .into_iter()
        .find(|screen| !links.iter().any(|link| link.starts_with(screen.as_str())))
}

/// Each comma-separated screen's name, without its states in parentheses. A
/// comma inside parentheses does not split, and an empty item does not count.
fn screen_names(list: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut name = String::new();
    let mut depth = 0usize;
    for c in list.chars().chain([',']) {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    names.push(trimmed.to_string());
                }
                name.clear();
            }
            _ if depth == 0 => name.push(c),
            _ => {}
        }
    }
    names
}

/// The text of each markdown link, `[text](url)`, on one line whose address
/// is a claude.ai page. An empty address or the plan shape's `<url>`
/// placeholder links no artifact.
fn link_texts(line: &str) -> Vec<&str> {
    line.match_indices("](")
        .filter(|(end, _)| line[end + 2..].starts_with("https://claude.ai/"))
        .filter_map(|(end, _)| {
            line[..end]
                .rfind('[')
                .map(|start| line[start + 1..end].trim())
        })
        .collect()
}
