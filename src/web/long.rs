// A list that grows with the memory shows its start and keeps the rest one step away.
use maud::{Html, html};

// The first few, then the rest behind one tap.
pub(super) fn some_then_more<T>(
    items: &[T],
    shown: usize,
    most: usize,
    draw: impl Fn(&[T]) -> Html,
    rest: impl FnOnce(usize) -> Html,
) -> Html {
    let (first, more) = items.split_at_checked(shown).unwrap_or((items, &[]));
    let (more, beyond) = more
        .split_at_checked(most.saturating_sub(shown))
        .unwrap_or((more, &[]));
    html! {
        (draw(first))
        @if !more.is_empty() {
            details.more {
                summary { "Show " (more.len()) " more" }
                (draw(more))
                @if !beyond.is_empty() { (rest(beyond.len())) }
            }
        }
    }
}

pub(super) fn fold(count: usize, what: &str, open: bool, rows: &Html) -> Html {
    html! {
        @if count > 0 {
            details open[open] {
                summary { (count) " " (what) }
                ul { (rows) }
            }
        }
    }
}

pub(super) struct Paged {
    pub(super) page: usize,
    pub(super) pages: usize,
    pub(super) start: usize,
    pub(super) end: usize,
}

impl Paged {
    pub(super) fn new(total: usize, per: usize, page: usize) -> Self {
        let pages = total.div_ceil(per).max(1);
        let page = page.clamp(1, pages);
        let start = (page - 1) * per;
        Self {
            page,
            pages,
            start,
            end: (start + per).min(total),
        }
    }

    pub(super) fn of<'a, T>(&self, items: &'a [T]) -> &'a [T] {
        items.get(self.start..self.end).unwrap_or_default()
    }

    pub(super) fn turns(&self, address: &str) -> Html {
        let joint = if address.contains('?') { '&' } else { '?' };
        html! {
            @if self.pages > 1 {
                nav.turns aria-label="Pages" {
                    @if self.page > 1 {
                        a.button href={ (address) (joint) "page=" (self.page - 1) } { "Previous" }
                    }
                    span.dim { "Page " (self.page) " of " (self.pages) }
                    @if self.page < self.pages {
                        a.button href={ (address) (joint) "page=" (self.page + 1) } { "Next" }
                    }
                }
            }
        }
    }
}
