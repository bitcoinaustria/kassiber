//! Trusted policy for declarative extension pages. No book, paths or grants.
use super::{identifier, plain, Extension, Result, INVALID};
use crate::sdk::{ui::*, Action, Input, Output, Scope};
use std::collections::HashSet;

fn label(text: &str) -> bool {
    !text.trim().is_empty() && plain(text, 80)
}

pub(super) fn validate_page(action: &Action) -> Result<()> {
    let Some(page) = &action.page else {
        return Ok(());
    };
    let mut ids = HashSet::new();
    if !matches!(action.input, Scope::File | Scope::None)
        || !action
            .outputs
            .iter()
            .all(|o| matches!(o, Output::Tables | Output::Portfolio))
        || !label(&page.title)
        || page.fields.len() > MAX_FIELDS
        || (!page.fields.is_empty() && action.input != Scope::File)
    {
        return Err(INVALID);
    }
    for field in &page.fields {
        if !identifier(&field.id) || !ids.insert(&field.id) || !label(&field.label) {
            return Err(INVALID);
        }
        match &field.control {
            Control::Decimal { scale } if *scale > 18 => return Err(INVALID),
            Control::Choice { options }
                if !(2..=16).contains(&options.len())
                    || options.iter().any(|o| !label(o))
                    || options.iter().collect::<HashSet<_>>().len() != options.len() =>
            {
                return Err(INVALID)
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn validate_input(action: &Action, input: &Input) -> Result<()> {
    let Some(page) = action.page.as_ref().filter(|p| !p.fields.is_empty()) else {
        return Ok(());
    };
    let invalid = "Invalid extension form";
    let form = input.form().map_err(|_| invalid)?;
    if form.len() != page.fields.len()
        || !page.fields.iter().all(|field| {
            form.get(&field.id)
                .is_some_and(|value| field.accepts(value))
        })
    {
        return Err(invalid);
    }
    Ok(())
}

impl Extension {
    /// Recheck the inspected package identity and page authority on every run.
    pub fn run_page(&self, pin: &str, name: &str, input: Input) -> Result<PageResult> {
        if self.digest != pin || self.action(name, input.scope())?.page.is_none() {
            return Err("Unknown or changed extension page");
        }
        if self.module.len() > MODULE_BYTES
            || match &input {
                Input::None => false,
                Input::File(_) => input.bytes().map_err(|_| INVALID)?.len() > FILE_BYTES,
                _ => true,
            }
        {
            return Err("Invalid desktop extension input");
        }
        let preview = self.run(name, input)?;
        let tables = preview.result.tables;
        let positions = preview.positions;
        // A finite number of native widgets, even for an adversarial reply.
        if tables.len() > 8
            || positions.len() > 100
            || tables
                .iter()
                .any(|t| t.columns.len() > 8 || t.rows.iter().flatten().any(|c| c.len() > 256))
            || tables
                .iter()
                .map(|t| (1 + t.rows.len()) * t.columns.len())
                .sum::<usize>()
                > 512
        {
            return Err("Extension result exceeds desktop limits");
        }
        Ok(PageResult { tables, positions })
    }
}
