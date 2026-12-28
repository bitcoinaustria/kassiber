//! Shared by the actual pipelines and the offline backend checks.
pub const INSTRUCTION: &str = include_str!("instruction.wgsl");
pub const REGISTERS: &str = include_str!("registers.wgsl");
pub const RAM: &str = include_str!("cycle.wgsl");
pub const COMMIT: &str = include_str!("commit.wgsl");

pub fn source(wide: bool, kernel: &str) -> String {
    let word = if wide {
        include_str!("word64.wgsl")
    } else {
        include_str!("word.wgsl")
    };
    [word, include_str!("field.wgsl"), kernel].concat()
}
