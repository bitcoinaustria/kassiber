//! The layout's rules: packing, reordering, size changes, adding and removing, and what a stored
//! document may contain.

use serde_json::json;

use super::Geo;
use super::model::{Cell, Layout, Size, Tile, WidgetId as W, pack};

fn t(id: W, size: Size) -> Tile {
    Tile { id, size }
}

fn at(cells: &[Cell], id: W) -> (u8, u16) {
    let c = cells.iter().find(|c| c.id == id).expect("placed");
    (c.x, c.y)
}

fn overlap(cells: &[Cell]) -> bool {
    cells.iter().enumerate().any(|(i, a)| {
        cells.iter().skip(i + 1).any(|b| {
            a.x < b.x + b.w
                && b.x < a.x + a.w
                && a.y < b.y + u16::from(b.h)
                && b.y < a.y + u16::from(a.h)
        })
    })
}

#[test]
fn small_tiles_share_a_row_and_never_overlap_in_any_order() {
    let tiles = [
        t(W::Stats, Size::Small),
        t(W::Recent, Size::Large),
        t(W::TaxYear, Size::Small),
        t(W::Assets, Size::Small),
        t(W::Flows, Size::Medium),
        t(W::Chart, Size::XLarge),
    ];
    for cols in [1u8, 2, 3, 4, 6] {
        let cells = pack(&tiles, cols);
        assert_eq!(cells.len(), tiles.len());
        assert!(!overlap(&cells), "{cols} columns");
        assert!(cells.iter().all(|c| c.x + c.w <= cols), "{cols} columns");
    }
    let cells = pack(&tiles, 4);
    assert_eq!(at(&cells, W::Stats), (0, 0));
    assert_eq!(at(&cells, W::Recent), (1, 0));
    assert_eq!(at(&cells, W::TaxYear), (3, 0));
    // The next small tile drops into the gap under the first one.
    assert_eq!(at(&cells, W::Assets), (0, 1));
    assert_eq!(at(&cells, W::Flows), (0, 2));
    assert_eq!(pack(&[], 4), vec![]);
}

#[test]
fn stored_layout_is_validated() {
    let l = Layout::from_json(&json!({"version": 2, "tiles": [
        {"id": "flows", "size": "large"},
        {"id": "ticker", "size": "small"},
        {"id": "chart", "size": "small"},
        {"id": "flows", "size": "medium"},
        {"id": "recent"},
        {"id": "taxYear", "size": 3},
        "holdings",
    ]}));
    assert_eq!(
        l.tiles(),
        &[
            t(W::Flows, Size::Large),
            t(W::Chart, Size::XLarge),
            t(W::Recent, Size::Large),
            t(W::TaxYear, Size::Medium)
        ]
    );
    for bad in [
        json!(null),
        json!("grid"),
        json!({}),
        json!({"version": 2}),
        json!({"version": 2, "tiles": "all"}),
        json!({"version": 9, "tiles": []}),
        json!([1, 2]),
    ] {
        assert_eq!(Layout::from_json(&bad), Layout::default(), "{bad}");
    }
}

/// A page squeezed behind the maximized side panel is narrower than one column: the rows keep a
/// positive height instead of a clamp range that panics.
#[test]
fn a_page_narrower_than_a_column_keeps_rows_measurable() {
    let tk = crate::theme::Tk::new(true, 1.0);
    for width in [0.0, 1.0, 20.0] {
        let geo = Geo::new(&tk, width);
        assert!(geo.row_h >= 1.0, "{width}: {}", geo.row_h);
        let geo = geo.with_rows(&[0.5, 400.0]);
        assert_eq!(geo.rows[0], 1.0);
        assert_eq!(geo.rows[1], geo.row_h);
    }
}
