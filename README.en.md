# Sashimi

**A small Rust x86-64 assembler that tracks where generated instructions and data came from.**

[日本語](README.md)

Sashimi builds assembly text and ELF64/COFF object files from typed instructions, symbols, and data. It can associate caller-provided `OriginId` values with the **section-relative byte ranges** of generated instructions and data.

Originally extracted from [Cerune](https://github.com/Cerune-Lang/Cerune)'s native code generator, Sashimi does not depend on Cerune's IR or ABI. It has no external crate dependencies.

> **Status: experimental, unstable API.** Targets x86-64 Linux (ELF64) and Windows (COFF). It is not a drop-in GNU assembler, linker, JIT, or runtime. It has not been published to crates.io.

## What it does

- **Encode typed instructions directly** — Build machine-code bytes from `Opcode`, `Register`, `Operand`, and related values, without building and reparsing assembly text.
- **Produce ASM and objects from one `Program`** — Represent instructions, labels, symbols, data, alignment, and references structurally; generate AT&T assembly or ELF64/COFF objects.
- **Track origins and generated locations** — Associate `OriginId` values with section-relative ranges; distinguish zero-byte `Marker` entries, synthetic entries, and relocation references.
- **Validate explicit targets and inputs** — Select Linux GNU or Windows MSVC x86-64 explicitly, with diagnostics tied to program entries and origins.
- **Retain the legacy text entry point** — Assemble the limited GNU-style assembly subset originally emitted by Cerune using `assemble(&str, Target)`.

```text
Caller (owns instruction selection, ABI, runtime, source mapping)
                         |
                Typed Program + OriginId
                         |
             +-----------+-----------+
             |                       |
        render_asm()           assemble_program()
             |                       |
       Assembly text           ELF64 / COFF object
                                + entry, symbol, reference locations
```

Sashimi handles **instruction/operand validation, encoding, layout, relocation, and object writing**. The caller chooses instructions and calling conventions, maps source locations to `OriginId`, and handles linking and execution.

## Try it

Clone the repository and run the included Rust examples:

```sh
git clone https://github.com/Cerune-Lang/Sashimi.git
cd Sashimi

# Show a typed instruction as assembly and machine-code bytes
cargo run --example typed

# Generate an object, assembly, and origin records (Linux x86-64)
cargo run --example program -- x86_64-unknown-linux-gnu target/program-linux
```

The second example writes `program.o`, `program.s`, and `origins.txt`. On Linux, you can link and run each generated artifact separately with Clang:

```sh
clang -fPIE -pie target/program-linux/program.o -o target/program-linux/from-object
clang -fPIE -pie target/program-linux/program.s -o target/program-linux/from-asm
./target/program-linux/from-object
./target/program-linux/from-asm
```

For Windows, specify `x86_64-pc-windows-msvc` and link with an appropriate toolchain. **Sashimi itself does not contain a linker or CLI**; these commands run bundled Rust examples.

### Use it from Rust

The crate is not published. You can use the Git repository as a dependency; pin a commit when reproducibility matters.

```toml
[dependencies]
sashimi-assembler = { git = "https://github.com/Cerune-Lang/Sashimi.git" }
```

This minimal typed `Program` returns 42. It generates **ASM and an object from the same input**, then shows where an instruction ended up in the machine-code section.

```rust
use sashimi_assembler::{
    Target,
    program::{assemble_program, render_asm, EntryKind, Linkage, OriginId,
              Program, Provenance, Section},
    typed::{Instruction, Opcode, Operand, Register, Width},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut p = Program::new(Target::X86_64UnknownLinuxGnu);
    let main = p.declare("main", Linkage::Global);
    let rax = Register::gpr(0, Width::Qword)?;

    p.push(EntryKind::Section(Section::Text), Provenance::synthetic());
    p.push(EntryKind::Label(main), Provenance::synthetic());
    p.push(
        EntryKind::Instruction(Instruction::new(
            Opcode::MovAbs64,
            vec![Operand::Immediate(42), rax.into()],
        )),
        Provenance::source(OriginId(7)),
    );
    p.push(
        EntryKind::Instruction(Instruction::new(Opcode::Ret, vec![])),
        Provenance::synthetic(),
    );

    let artifact = assemble_program(&p)?;
    std::fs::write("main.o", &artifact.object)?;
    println!("{}", render_asm(&p)?);

    let tracked = artifact.entries.iter()
        .find(|entry| entry.provenance.origins.contains(&OriginId(7)))
        .expect("the movabs instruction has OriginId(7)");
    println!("{:?}", tracked.range);
    Ok(())
}
```

The main part of the generated assembly has two instructions (the actual output also includes symbol and origin annotations):

```asm
movabsq $42, %rax
retq
```

The `movabsq` instruction encodes to `48 b8 2a 00 00 00 00 00 00 00` (10 bytes). The caller-assigned `OriginId(7)` maps to **`[0, 10)` in the `.text` section**. The `retq` entry is separately marked as synthetic.

`artifact.entries` stores **section-relative offsets in Sashimi's generated object**, not absolute object-file offsets or linked addresses. For more detail, see the [single-instruction `typed` API](docs/design/typed-instructions.en.md) and the full [`examples/program.rs`](examples/program.rs), which includes branches and relocations.


## Encode instructions in Cerune

The first step in [porting Sashimi to Cerune](https://github.com/Cerune-Lang/Sashimi/issues/2) covers integer and comparison instructions used by [Ribuné](https://github.com/Cerune-Lang/Ribune). Pass a typed instruction to `encode` in [x64.ceru](cerune/x64.ceru) to obtain its bytes.

| Input | Bytes (hex) | Meaning |
| --- | --- | --- |
| `movabsq $5, %r10` | `49 ba 05 00 00 00 00 00 00 00` | Load 5 into r10 using an eight-byte little-endian immediate |
| `addq %r10, %rax` | `4c 01 d0` | Add r10 to rax |
| `subq %rax, %r10` | `49 29 c2` | Subtract rax from r10 |
| `imulq %r10, %rax` | `49 0f af c2` | Put the low 64 bits of the signed product in rax |
| `xorl %edx, %edx` | `31 d2` | XOR edx with itself to clear all of rdx |
| `cmpq $-1, %r10` | `49 83 fa ff` | Compare the divisor in r10 with −1 and set the flags |
| `cqto` | `48 99` | Fill rdx with the sign bit of rax to form a 128-bit dividend |
| `idivq %r10` | `49 f7 fa` | Divide the signed dividend in rdx and rax by r10, leaving the quotient in rax and remainder in rdx |
| `movq %rdx, %rax` | `48 89 d0` | Copy the remainder from rdx into the return register rax |
| `movq %rax, 32(%rsp)` | `48 89 44 24 20` | Store rax in a stack slot |
| `movq 128(%rsp), %r10` | `4c 8b 94 24 80 00 00 00` | Load a stack slot into r10 |
| `cmpq %r10, %rax` | `4c 39 d0` | Compare rax with r10 and set the flags |
| `setl %al` | `0f 9c c0` | Set al to 1 if signed rax was less than r10, otherwise 0 |
| `movzbq %al, %rax` | `48 0f b6 c0` | Zero-extend al into rax |
| `testq %rax, %rax` | `48 85 c0` | Test whether rax is zero |
| `retq` | `c3` | Return to the caller |

Use `SignedMul64` for two-register multiplication. For division, `SignExtendRax` prepares the dividend and `SignedDiv64` computes the quotient and remainder. [Ribuné](https://github.com/Cerune-Lang/Ribune/blob/ae38da60006c3e05b18f8e0aa4412a9f87c8a31e/src/x64.ceru) first checks for a zero divisor and for the minimum `i64` divided by −1, since either case would trigger a CPU exception.

For example, division by −1 always gives a remainder of zero. To encode Ribuné’s remainder calculation in Sashimi, clear rdx with `Xor32 { src: 2u8, dst: 2u8 }`, check the divisor with `CmpImm8To64 { value: -1, dst: 10u8 }` and skip the division if the divisor is −1. Finally, `Mov64 { src: 2u8, dst: 0u8 }` copies the remainder from rdx into rax.

The CPU sign-extends the immediate in `cmpq` to 64 bits. Choose the form that fits the value and the desired instruction length.

| Instruction | Immediate range | Bytes for `cmpq $-1, %r10` (hex) |
| --- | --- | --- |
| `CmpImm8To64` | `i8` (−128 to 127) | `49 83 fa ff` (4 bytes) |
| `CmpImm64` | `i32` (−2,147,483,648 to 2,147,483,647) | `49 81 fa ff ff ff ff` (7 bytes) |

The [Rust API](src/typed.rs) emits the same seven bytes as `CmpImm64` when `Opcode::Cmp64` takes an `Operand::Immediate` and a 64-bit register.

`Test32` updates flags from the low 32 bits of two registers. Ribuné checks for failure with `testl %eax, %eax` (`85 c0`) after printing and `testl %edx, %edx` (`85 d2`) after returning from a function. A REX prefix is needed only when either register is numbered 8 through 15.

`Set8`, `JumpIf8` and `JumpIf32` share nine conditions. These cover equality and inequality, four signed orderings, unsigned `Above` and `AboveEqual`, and signed `Overflow`. Byte registers 4 through 7 select spl, bpl, sil and dil. For example, `sete %spl` needs a leading `40`. Omitting it changes the destination to ah.

The caller chooses a form and supplies `displacement`, measured in bytes from the end of the instruction to the target. A jump starting at 100 and targeting 112 takes `10` in `Jump8` (112 − 102) and `7` in `Jump32` (112 − 105).

| Instruction | Displacement | Length in bytes |
| --- | --- | ---: |
| `Jump8`, `JumpIf8` | `i8` | 2 |
| `Jump32`, `Call32` | `i32` | 5 |
| `JumpIf32` | `i32` | 6 |

Registers are numbered 0 through 15. `InvalidRegister` reports the first invalid number, checking the first operand before the second. The [external reference example](cerune/object_pair.ceru) lets the linker resolve a target.

`Load64` and `Store64` add a signed 32-bit displacement to a base register. For example, `32(%rsp)` addresses the byte 32 bytes above rsp. A displacement from −128 to 127 fits in one byte. Larger magnitudes outside that range take four bytes. Zero takes one byte for rbp and r13 and is omitted for all other bases.

#### Reading a byte from a string

For Ribuné’s `i64(text[index])`, r10 points to an eight-byte length followed by the UTF-8 bytes. The zero-based index is in rax. These instructions appear on either side of the branches.

| Operation | Instruction | Assembly | Bytes (hex) |
| --- | --- | --- | --- |
| Compare the index with the byte count | `CmpLoad64` | `cmpq (%r10), %rax` | `49 3b 02` |
| In range, read one byte and zero-extend it | `MovzxIndexed8To64` | `movzbq 8(%r10,%rax), %rax` | `49 0f b6 44 02 08` |
| Out of range, load −1 | `MovImm32To64` | `movq $-1, %rax` | `48 c7 c0 ff ff ff ff` |
| Compare with 255 to detect failure on an unsigned branch | `CmpRaxImm32` | `cmpq $255, %rax` | `48 3d ff 00 00 00` |

`MovzxIndexed8To64` checks the base, index and destination in that order. All registers except rsp (4) can serve as the index. REX.X identifies r12 (12). `CmpRaxImm32` targets rax and always takes six bytes, even when the immediate fits in one byte.

#### Running the checks locally

Run these commands from the repository root with Cerune v0.12.0. [Example tests](cerune/encoding.ceru) check exact bytes and invalid operands.

[The instruction test](cerune/corpus.ceru) decodes 6,848 instructions covering 16 registers and nine conditions. The last group includes 149 jumps and calls, with displacements at both ends of the `i8` and `i32` ranges. `project test` runs four groups on HIR, MIR, SSA and VM. The groups produce 8,113, 8,140, 8,213 and 8,937 bytes respectively.

Run `cerune run cerune/corpus.ceru` for the total of 33,403 bytes. `--dump` prints one row per instruction. To inspect a single range, add `0-3`, `4-7`, `8-11` or `12-15` before `--dump`.

```sh
cerune check cerune/x64.ceru
cerune check cerune/labels.ceru
cerune project test --manifest Cerune.toml --tests Cerune.test.toml --allow-read .
cerune run cerune/corpus.ceru -- --dump
cerune run cerune/corpus.ceru -- 4-7 --dump
```

### Branch to a local label

Pass a sequence of `Label` (mark a position), `Emit` (place an instruction) and `To` (branch or call a label) to `assemble(borrow items)` in [labels.ceru](cerune/labels.ceru). Label IDs range from zero to the number of input items minus one.

In the [example](cerune/label_tests.ceru), a jump at offset 0 targets offset 28. The next instruction starts at 2, so the displacement is 26 and the bytes are `eb 1a`. Item `i` occupies bytes from `offsets[i]` up to but excluding `offsets[i + 1]`. Both offsets are equal for a label.

`Jump8` and `JumpIf8` reach displacements from −128 to 127 bytes. For a longer distance, `OutOfRange` reports the item index, label ID and required displacement. The caller can then select `Jump32` or `JumpIf32`.

### Build and link two objects

Use [Cerune v0.12.0](https://github.com/Cerune-Lang/Cerune/releases/tag/v0.12.0) for the little-endian functions in `std:bytes`. Check the four file creation grants and their SHA-256 in `project plan` and select an empty output directory.

```sh
cerune project check --manifest Cerune.toml --allow-read .
cerune project test --manifest Cerune.toml --tests Cerune.object.test.toml --allow-read .
cerune project plan object-pair --manifest Cerune.toml
mkdir -p target/pair
cerune project run object-pair --manifest Cerune.toml --allow-read . --permissions-sha256 af652a9fff2b49e8906ed4ea397be4a02f7f5867c2ebd47d4bf836ecbf8dc8b9 --file-root target/pair
```

In the [example](cerune/object_pair.ceru), `main` in the first object jumps to the external function `ribune_answer`. The second object defines the function. Running the linked program returns exit code 37.

| Target | Link command | Reference at offset 1 |
| --- | --- | --- |
| Linux x86-64 | `clang target/pair/first.o target/pair/second.o -o target/pair/app` | ELF64 PLT32 with addend −4 |
| Windows x86-64 | `clang target/pair/first.obj target/pair/second.obj -o target/pair/app.exe` | COFF REL32 with four zero bytes in the instruction |

From the repository root, run [the comparison script](scripts/check-object-pair.sh) with `bash scripts/check-object-pair.sh`. It uses Cerune v0.12.0, Bash, cmp, Rust and Clang. It compares all four files, printed positions and traces from HIR, MIR, SSA and VM, checks the files against Rust output, then links the host pair and checks for exit code 37.

With a development build that includes [Cerune #640](https://github.com/Cerune-Lang/Cerune/pull/640), use `bash scripts/check-object-pair.sh --images` to include replays from saved IR and VM files. The script prints the directory under `target/` where it keeps the images with their embedded sources and each route’s results.

In [object.ceru](cerune/object.ceru), `emit` writes `.text`, symbols and external references in the requested format. Supply references in field order, each covering four non-overlapping zero bytes. Returned offsets count bytes from the start of the file. The example prints the file name, `[text start, relocation table start, file length]` and the symbol row offsets in input order. In `first.o`, the symbol row for `main` starts at 176 and the jump instruction starts at 64.

## Scope and limitations

| Area | Current support |
| --- | --- |
| Targets | Linux x86-64 (ELF64); Windows x86-64 (COFF) |
| Input | Typed instructions and `Program`; limited GNU-style ASM subset from Cerune |
| Output | Encoded instruction bytes, AT&T ASM, object files, section-relative origins/symbols/references |
| Core operations | Registers, immediates, memory, branches, RIP-relative references, Text/ReadOnlyData/Data, alignment, relocations |
| Typed `Program` | Indirect calls through 64-bit general-purpose registers, external symbol address loads on Linux (`movq` with `@GOTPCREL`) |
| Future work | General GNU assembler compatibility, arbitrary sections, indirect jumps, TLS, dynamic linking, linked-address mappings, stable API, CLI |

For supported opcodes and relocation details, see the [typed instruction API](docs/design/typed-instructions.en.md) and [Program API](docs/design/typed-program.en.md).

## Testing and use in Cerune

Windows and Linux CI cover unit and documentation tests plus external linking/execution of both ASM and object outputs. A [fixed extraction fixture](tests/fixtures/extraction/README.en.md) and `SOURCE_SNAPSHOT.json` preserve the original code bytes for migration comparisons.

```sh
SASHIMI_TEST_CLANG=clang cargo test --all-targets
python3 scripts/verify_snapshot.py
```

In PowerShell, first set `$env:SASHIMI_TEST_CLANG = 'clang'`. Without Clang configured, external link/run comparisons are skipped.

Cerune **now builds a typed Sashimi `Program` from native LIR and produces ASM and objects from that same program** ([Cerune PR #191](https://github.com/Cerune-Lang/Cerune/pull/191)). The migration compared generated objects and linked execution against the earlier emitter. This establishes migration equivalence, not a proof that the entire encoder is correct.

## Design and roadmap

[Documentation index and bilingual/link checks](docs/README.en.md)

- [Typed assembly and generated locations](docs/design/typed-assembly.en.md)
- [Typed single-instruction API](docs/design/typed-instructions.en.md)
- [Program/object/provenance API](docs/design/typed-program.en.md)
- [Plan to port parts of Sashimi into Cerune (Issue #2)](https://github.com/Cerune-Lang/Sashimi/issues/2)

## License

This project is dual-licensed under **MIT OR Apache-2.0**. See the [MIT license](LICENSE-MIT) and [Apache-2.0 license](LICENSE-APACHE).
