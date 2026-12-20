//! Compare complete Cerune objects with the two existing Rust input paths.
use sashimi_assembler::{
    Target, assemble,
    program::{EntryKind, Linkage, Program, Provenance, Section, assemble_program},
    typed::{Instruction, Opcode, Operand},
};
use std::{fs, path::Path, process::Command};

fn caller(target: Target) -> Vec<u8> {
    let mut program = Program::new(target);
    let main = program.declare("main", Linkage::Global);
    let answer = program.declare("ribune_answer", Linkage::External);
    let source = program.declare("cerune_origin_n1_start", Linkage::Local);
    let mir = program.declare("cerune_origin_mir_main_bb0", Linkage::Local);
    program.push(EntryKind::Section(Section::Text), Provenance::synthetic());
    for id in [main, source, mir] {
        program.push(EntryKind::Label(id), Provenance::synthetic());
    }
    program.push(
        EntryKind::Instruction(Instruction::new(
            Opcode::Jump,
            vec![Operand::Symbol(answer)],
        )),
        Provenance::synthetic(),
    );
    assemble_program(&program).unwrap().object
}

const PROVIDER: &str = "
.text
.globl ribune_answer
ribune_answer:
  movabsq $37, %rax
  jmp marker_8
  movabsq $1, %rax
marker_8:
  retq
";

fn check(path: &Path, expected: &[u8]) {
    let actual = fs::read(path).unwrap();
    assert_eq!(actual.len(), expected.len(), "size of {}", path.display());
    if let Some(i) = actual.iter().zip(expected).position(|(a, b)| a != b) {
        panic!(
            "{} byte {i}: Cerune {}, Rust {}",
            path.display(),
            actual[i],
            expected[i]
        );
    }
}

#[test]
#[ignore = "CI supplies the output directory of the Cerune object-pair application"]
fn compare_objects_and_run_host_pair() {
    let root = std::env::var_os("SASHIMI_CERUNE_OBJECTS").expect("set SASHIMI_CERUNE_OBJECTS");
    let dir = Path::new(&root);
    for (target, suffix) in [
        (Target::X86_64UnknownLinuxGnu, "o"),
        (Target::X86_64PcWindowsMsvc, "obj"),
    ] {
        check(&dir.join(format!("first.{suffix}")), &caller(target));
        check(
            &dir.join(format!("second.{suffix}")),
            &assemble(PROVIDER, target).unwrap(),
        );
    }

    let suffix = if cfg!(windows) { "obj" } else { "o" };
    let executable = dir.join(format!("pair{}", std::env::consts::EXE_SUFFIX));
    assert!(!executable.exists());
    let link = Command::new("clang")
        .arg(dir.join(format!("first.{suffix}")))
        .arg(dir.join(format!("second.{suffix}")))
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        link.status.success(),
        "{}",
        String::from_utf8_lossy(&link.stderr)
    );
    let run = Command::new(&executable).output().unwrap();
    assert_eq!(run.status.code(), Some(37));
    assert!(run.stdout.is_empty() && run.stderr.is_empty());
}
