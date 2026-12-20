use super::{Target, encode, parse};
#[test]
fn fixed_instruction_encoding() {
    assert_eq!(encode::instruction("retq").unwrap().0, [0xc3]);
    assert_eq!(encode::instruction("ud2").unwrap().0, [0x0f, 0x0b]);
    assert_eq!(
        encode::instruction("callq printf").unwrap().0,
        [0xe8, 0, 0, 0, 0]
    );
}
#[test]
fn external_call_relocation_is_retained() {
    let object = parse::assemble(".text\ncallq printf\nretq\n").unwrap();
    assert_eq!(object.relocations.len(), 1);
    assert_eq!(object.relocations[0].symbol, "printf");
    assert_eq!(object.relocations[0].addend, -4);
    assert!(object.relocations[0].call);
}
#[test]
fn object_file_magic_and_invalid_input() {
    let source = ".text\n.globl main\nmain:\nretq\n";
    let elf = super::assemble(source, Target::X86_64UnknownLinuxGnu).unwrap();
    assert_eq!(&elf[0..4], b"\x7fELF");
    let coff = super::assemble(source, Target::X86_64PcWindowsMsvc).unwrap();
    assert_eq!(&coff[0..2], &[0x64, 0x86]);
    assert!(
        super::assemble(
            ".text\nthis_is_not_an_instruction\n",
            Target::X86_64UnknownLinuxGnu
        )
        .is_err()
    );
}

#[test]
fn relocations_in_both_symbol_groups_match_the_original_encoder() {
    // The first global sorts before both locals by name. Repeated references
    // to one external must still use a single symbol table entry.
    let source = ".text
callq api
leaq zebra(%rip), %rax
leaq apple(%rip), %rax
callq api
leaq middle(%rip), %rax
retq
.section .rodata
zebra:
.byte 1
.globl apple
apple:
.byte 2
middle:
.byte 3
";
    let object = parse::assemble(source).unwrap();
    let symbols: Vec<_> = object.symbols.iter().map(|s| s.name.as_ref()).collect();
    assert_eq!(symbols, ["middle", "zebra", "api", "apple"]);
    assert_eq!(object.relocations.len(), 5);
    for target in [Target::X86_64UnknownLinuxGnu, Target::X86_64PcWindowsMsvc] {
        let expected = crate::extracted::assemble(source, target).unwrap();
        assert_eq!(super::assemble(source, target).unwrap(), expected);
    }
}

#[test]
fn short_and_long_aliases_keep_their_rows_and_relocations() {
    use super::program::{EntryKind, Linkage, Program, Provenance, Section, assemble_program};

    for target in [Target::X86_64UnknownLinuxGnu, Target::X86_64PcWindowsMsvc] {
        let mut p = Program::new(target);
        p.push(EntryKind::Section(Section::Text), Provenance::synthetic());
        let mut source = String::from(".text\n");
        let mut label = |name: &str| {
            let id = p.declare(name, Linkage::Local);
            p.push(EntryKind::Label(id), Provenance::synthetic());
            source.push_str(name);
            source.push_str(":\n");
        };
        // COFF stores exactly eight bytes inline. The next byte changes
        // the representation, even when both labels have the same offset.
        label("abcdefgh");
        label("abcdefghi");
        for i in (0..512).rev() {
            label(&format!("cerune_origin_n{i}_fn_0"));
        }
        let expected = crate::extracted::assemble(&source, target).unwrap();
        let artifact = assemble_program(&p).unwrap();
        assert_eq!(artifact.symbols.len(), 514);
        assert!(
            artifact
                .symbols
                .iter()
                .all(|s| s.position.unwrap().offset == 0)
        );
        assert_eq!(artifact.object, expected);
        assert_eq!(super::assemble(&source, target).unwrap(), expected);

        source.push_str("callq external_function\nretq\n.data\nfieldname:\n.byte 6\n");
        let relocated = crate::extracted::assemble(&source, target).unwrap();
        assert_eq!(super::assemble(&source, target).unwrap(), relocated);
    }
}

#[test]
fn empty_tables_match_the_original_encoder() {
    for target in [Target::X86_64UnknownLinuxGnu, Target::X86_64PcWindowsMsvc] {
        let source = ".text\nretq\n";
        assert_eq!(
            super::assemble(source, target).unwrap(),
            crate::extracted::assemble(source, target).unwrap()
        );
    }
}
