pub mod capture_settings;
pub mod desktop_pet;
pub mod clipboard;
pub mod dashboard;
pub mod history;
pub mod key_mapper;
pub mod settings;
pub mod taskbar_widget;
pub mod translation;

/// Invalidate an outstanding load as soon as the query changes, including
/// the debounce interval before a replacement request is started.
#[derive(Default)]
struct ListQuery(u64);

impl ListQuery {
    fn advance(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(1);
        self.0
    }

    fn accepts(&self, generation: u64) -> bool {
        self.0 == generation
    }
}

#[test]
fn list_latest_query_wins() {
    let mut query = ListQuery::default();
    let first = query.advance();
    query.advance();
    assert!(!query.accepts(first));
    let newest = query.advance();
    assert!(query.accepts(newest));
    assert!(!query.accepts(first));
    query.advance();
    assert!(!query.accepts(newest));
}
