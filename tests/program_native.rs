//! Opt-in external-tool comparison. CI sets SASHIMI_TEST_CLANG and requires it to work.
#![cfg(all(
    target_arch = "x86_64",
    any(target_os = "linux", target_os = "windows")
))]
#[path = "../examples/support/program.rs"]
mod support;

use sashimi_assembler::{Target, program::*, typed::*};
use std::process::{Command, Output};

fn check_object_and_asm(name: &str, p: &Program, check: impl Fn(Output)) {
    let Some(clang) = std::env::var_os("SASHIMI_TEST_CLANG") else {
        eprintln!("external link/run comparison not run: set SASHIMI_TEST_CLANG (required in CI)");
        return;
    };
    let dir = std::env::temp_dir().join(format!("sashimi-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("program.o"), assemble_program(p).unwrap().object).unwrap();
    std::fs::write(dir.join("program.s"), render_asm(p).unwrap()).unwrap();
    for extension in ["o", "s"] {
        let executable = dir.join(format!("program-{extension}.exe"));
        let mut command = Command::new(&clang);
        if cfg!(target_os = "linux") {
            command.args(["-fPIE", "-pie"]);
        }
        let out = command
            .arg(dir.join(format!("program.{extension}")))
            .arg("-o")
            .arg(&executable)
            .output()
            .expect("clang must be available when SASHIMI_TEST_CLANG is set");
        assert!(
            out.status.success(),
            "link {extension}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        check(Command::new(executable).output().unwrap());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn host_target() -> Target {
    if cfg!(windows) {
        Target::X86_64PcWindowsMsvc
    } else {
        Target::X86_64UnknownLinuxGnu
    }
}

#[test]
fn program_asm_and_object_link_and_execute_with_external_branches() {
    let p = support::example_program(host_target());
    let a = assemble_program(&p).unwrap();
    assert_eq!(
        a.references
            .iter()
            .filter(|r| if cfg!(target_os = "linux") {
                r.kind == ReferenceKind::ElfPlt32
            } else {
                r.kind == ReferenceKind::CoffRel32
                    && p.symbols[r.symbol.0].linkage == Linkage::External
            })
            .count(),
        3
    );
    check_object_and_asm("program", &p, |out| {
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
            "Sashimi typed Program\n".repeat(3)
        );
        assert!(out.stderr.is_empty());
    });
}

#[test]
fn indirect_register_call_executes_from_both_artifacts() {
    let mut p = Program::new(host_target());
    let main = p.declare("main", Linkage::Global);
    let callee = p.declare("callee", Linkage::Local);
    let r = |n| Operand::from(Register::gpr(n, Width::Qword).unwrap());
    for e in [
        EntryKind::Section(Section::Text),
        EntryKind::Label(main),
        EntryKind::Instruction(Instruction::new(
            Opcode::Sub64,
            [Operand::Immediate(40), r(4)],
        )),
        EntryKind::Instruction(Instruction::new(
            Opcode::Lea64,
            [Operand::RipRelative(callee), r(11)],
        )),
        EntryKind::Instruction(Instruction::new(Opcode::Call, [r(11)])),
        EntryKind::Instruction(Instruction::new(
            Opcode::Add64,
            [Operand::Immediate(40), r(4)],
        )),
        EntryKind::Instruction(Instruction::new(Opcode::Ret, [])),
        EntryKind::Label(callee),
        EntryKind::Instruction(Instruction::new(
            Opcode::Mov64,
            [Operand::Immediate(17), r(0)],
        )),
        EntryKind::Instruction(Instruction::new(Opcode::Ret, [])),
    ] {
        p.push(e, Provenance::synthetic());
    }
    check_object_and_asm("indirect", &p, |out| {
        assert_eq!(out.status.code(), Some(17))
    });
}

#[test]
#[cfg(target_os = "linux")]
fn got_load_dereferences_stderr_before_calling_fputc() {
    let mut p = Program::new(host_target());
    let main = p.declare("main", Linkage::Global);
    let stderr = p.declare("stderr", Linkage::External);
    let fputc = p.declare("fputc", Linkage::External);
    let r11 = Register::gpr(11, Width::Qword).unwrap();
    let rsi = Register::gpr(6, Width::Qword).unwrap();
    let rdi = Register::gpr(7, Width::Qword).unwrap();
    p.push(EntryKind::Section(Section::Text), Provenance::synthetic());
    p.push(EntryKind::Label(main), Provenance::synthetic());
    // The GOT slot holds &stderr. The next load gets the FILE * argument.
    for instruction in [
        Instruction::new(Opcode::Mov64, [Operand::GotPcRelative(stderr), r11.into()]),
        Instruction::new(
            Opcode::Mov64,
            [Memory::new(r11, None, 0).unwrap().into(), rsi.into()],
        ),
        Instruction::new(Opcode::Mov64, [Operand::Immediate(65), rdi.into()]),
        Instruction::new(Opcode::Jump, [Operand::Symbol(fputc)]),
    ] {
        p.push(EntryKind::Instruction(instruction), Provenance::synthetic());
    }
    check_object_and_asm("got", &p, |out| {
        assert_eq!(out.status.code(), Some(65));
        assert_eq!(out.stderr, b"A");
        assert!(out.stdout.is_empty());
    });
}
