//! Shared working-set budget for detached tables, from the staged worksheet
//! through the host's document projection. Charge empty cells too. The PDF
//! renderer also builds page layouts and glyph runs.
pub struct Budget {
    remaining: usize,
    pdf: bool,
}

impl Budget {
    pub fn new(pdf: bool) -> Self {
        Self {
            remaining: 24 * 1024 * 1024,
            pdf,
        }
    }

    pub fn accept(&mut self, row: &[String]) -> bool {
        let bytes = row.iter().map(String::len).sum::<usize>();
        let cost = if self.pdf {
            512 + 192 * row.len() + 16 * bytes
        } else {
            32 + 48 * row.len() + bytes
        };
        let Some(left) = self.remaining.checked_sub(cost) else {
            return false;
        };
        self.remaining = left;
        true
    }
}

#[test]
fn empty_cells_and_pdf_layout_count_against_the_budget() {
    let mut budget = Budget::new(false);
    let row = vec![String::new(); 32];
    assert!(budget.accept(&row));
    budget.remaining = 2048;
    assert!(budget.accept(&row));
    assert!(!budget.accept(&row));
    assert!(!Budget {
        remaining: 2048,
        pdf: true
    }
    .accept(&row));
}
