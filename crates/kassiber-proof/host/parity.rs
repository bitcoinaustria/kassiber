// Included in the pinned ELF decoder's tests by check.sh.
#[test]
fn both_program_images_match_the_pinned_decoder() {
    let programs = std::path::PathBuf::from(std::env::var_os("KASSIBER_PROOF_PROGRAMS").unwrap());
    for name in ["report.elf", "funds.elf"] {
        let elf = std::fs::read(programs.join(name)).unwrap();
        let profile = jolt_riscv::RV64IMAC_JOLT_ALL_INLINES;
        let expected = crate::image::upstream::decode_elf(&elf, profile).unwrap();
        let actual = super::decode_elf(&elf, profile).unwrap();
        assert_eq!(actual.entry_address, expected.entry_address, "{name}");
        assert_eq!(actual.program_end, expected.program_end, "{name}");
        // Avoid dumping millions of addresses or instructions on failure.
        assert!(actual.memory_init == expected.memory_init, "{name} RAM");
        assert!(actual.instructions == expected.instructions, "{name} code");
    }
}

#[test]
fn overlapping_code_keeps_the_original_section_order() {
    // Two encodings of addi ra,ra,imm share the last two bytes. Sorting
    // before applying the writes would make one of the two orders wrong.
    for (reverse, immediate) in [(false, 2), (true, 1)] {
        let mut sections = [
            text_section(RAM_START_ADDRESS, &[0x93, 0x80, 0x10, 0x00]),
            text_section(RAM_START_ADDRESS + 2, &[0x20, 0x00]),
        ];
        if reverse {
            sections.reverse();
        }
        let elf = build_elf64(&sections);
        let expected = crate::image::upstream::decode_elf(&elf, RV64IMAC_JOLT).unwrap();
        let actual = decode_elf(&elf, RV64IMAC_JOLT).unwrap();
        assert_eq!(actual.memory_init, expected.memory_init);
        assert!(actual.instructions == expected.instructions);
        assert_eq!(actual.instructions.len(), 1);
        assert_eq!(actual.instructions[0].row().operands.imm, immediate);
    }
}
