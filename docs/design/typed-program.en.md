# Typed Program API

[日本語](typed-program.ja.md)

Stage 2 of the [overall design](typed-assembly.en.md). One `Program` produces assembly, ELF64/COFF objects and provenance mappings. Object generation does not pass through assembly text or a parser. The caller chooses instructions, ABI and runtime behavior.

## Inputs and results

| API/value | Contract |
| --- | --- |
| `Program::new(Target)` | Explicit x86-64 Linux GNU or Windows MSVC target; never inferred from the running OS |
| `declare(name, Linkage)` | Returns a Program-local SymbolId. Local/Global require exactly one definition; External forbids definitions |
| `push(EntryKind, Provenance)` | Returns an input-order EntryId: Section, Label, Instruction, Data, CString, Data32, Data64, Align or Marker |
| `Operand::Symbol` / `RipRelative` | Explicit branch / RIP-relative symbol references; no name-based meaning |
| `Operand::GotPcRelative` | Load an external symbol address from the GOT on Linux x86-64 |
| `assemble_program(&Program)` | Returns object bytes and entry, symbol and reference locations |
| `render_asm(&Program)` | Validates the same input and renders target-specific AT&T assembly |
| `ProgramDiagnostic` | Validate/Encode/Resolve/Object phase, reason, related EntryId, OriginId and SymbolId |

IDs are indices into each input array. They do not establish identity across Programs or array edits. Symbol declarations belong to the symbol table and have no EntryId. External declarations have no position; definitions have a section and offset.

Symbol names follow `[A-Za-z_.][A-Za-z0-9_.]*`, excluding a lone `.`. Duplicate names, invalid IDs, undefined internal symbols, external definitions and branches into data are rejected. Prefixes such as `cerune_` and `.L` have no special meaning.

## Layout and relocations

| Item | Implementation |
| --- | --- |
| Sections | Text, ReadOnlyData, Data; explicitly select one before labels, instructions, data, alignment or markers |
| Data | Preserve raw bytes; no implicit NUL, newline conversion or Unicode normalization. Empty Data sections are retained |
| CString | Appends one NUL to the UTF-8 bytes and keeps embedded NULs and line endings. |
| Data32 / Data64 | Store u32/u64 bit patterns as 4/8 little-endian bytes and render .long/.quad. No value conversion or implicit alignment; floating-point meaning belongs to the caller |
| Align | Power-of-two exponent: 0–16 for ELF, 0–13 for COFF. Fill Text with 0x90 and other sections with zero; also set object section alignment. Minimum object alignment is 16 bytes |
| Branches | call, jmp and 16 jcc conditions, using fixed 32-bit displacements. Resolve Text references directly; no short-branch optimization |
| ELF | PLT32 (`@PLT`) for external branches, PC32 for direct references to other sections or external data, GOTPCREL for external symbol address loads |
| COFF | REL32 for unresolved references, including addends for trailing instruction immediates |
| int | Only `int $0x29`, matching the existing encoder |

`CString` renders ASCII format strings with `.asciz`. Embedded NULs, non-ASCII bytes and control characters other than LF use `.byte` sequences.

References to definitions in the same `Program`’s `Text` section resolve locally, including definitions exported with `Global` linkage.

For a `jmp` to an external function, the legacy `assemble(&str, Target)` uses PC32 in ELF. Typed `Program` input produces PLT32, which the tests also link and run as a PIE.

### Loading an external symbol address on Linux

To use the external variable `stderr` in a position-independent executable (PIE), declare it with `Linkage::External`. Use `Operand::GotPcRelative(id)` as the source of `Opcode::Mov64` and a 64-bit general-purpose register as the destination.

```asm
movq stderr@GOTPCREL(%rip), %r11
movq 0(%r11), %rsi
```

The first instruction reads the address `&stderr` from the Global Offset Table (GOT). The second reads the value of `stderr` (a `FILE *`) at that address. The [Linux execution test](../../tests/program_native.rs) passes the value to `fputc` and checks for `A` on standard error in executables linked from both the object and the assembly.

To pass an external function as a callback, use the address loaded by the first instruction directly as the argument.

Sashimi emits `R_X86_64_GOTPCREL` (type 9, addend −4) for the four-byte displacement in the first instruction. Find `ReferenceKind::ElfGotPcRel` in `Artifact.references` to trace the instruction, symbol and displacement field. A direct reference to external data with `Operand::RipRelative` still uses PC32. Its suitability for PIE depends on the linker and layout.

Only the Linux x86-64 typed `Program` accepts this form. COFF, internal definitions, other opcodes and stores produce a `Phase::Validate` diagnostic. Use `assemble_program` or `render_asm` for instructions with symbols.

### Symbol numbers used by the linker

The [relocation test](../../src/object/tests.rs) reads data addresses and calls the external function `api` twice. Sashimi currently lists local symbols first, followed by exported and external symbols. It sorts each group by name and uses binary search to find each reference.

| Symbol | Definition | ELF index | COFF index |
| --- | --- | ---: | ---: |
| `middle` | Local data | 1 | 0 |
| `zebra` | Local data | 2 | 1 |
| `api` | External function | 3 | 2 |
| `apple` | Exported data | 4 | 3 |

ELF reserves index 0 for a null entry. Both calls to `api` therefore use index 3 in ELF and index 2 in COFF.

Before reserving the output buffer, the writer checks the indices and offsets it will encode.

- For [ELF64 relocations](https://gabi.xinuos.com/elf/06-reloc.html), the last symbol index must fit in 32 bits. The writer also checks that the number of local names plus one fits in the symbol table's 32-bit [`sh_info` field](https://gabi.xinuos.com/elf/03-sheader.html).
- For [COFF](https://learn.microsoft.com/en-us/windows/win32/debug/pe-format), the writer limits the combined size of headers, sections, relocations, symbol rows and strings to 4,294,967,295 bytes. It accepts up to 65,535 relocations.

Each section can occupy up to 2,147,483,647 bytes in either format. Available memory also limits the output size. A [regression test](../../src/object/tests.rs) puts an external function after one million local names and checks that a call targets row 1,000,001 in ELF64 and row 1,000,000 in COFF.

### Preserving names at the same position

A source label and a MIR label can point to the same instruction. Each name keeps its own row so that a reader can find that instruction by either name.

| Format | Bytes per symbol | Name storage |
| --- | ---: | --- |
| ELF64 | 24 | The first byte of `.strtab` is NUL. Each row records the starting offset of its name in 32 bits. |
| COFF | 18 | Names up to eight bytes fit in the row. Longer names go into a string table whose offsets include its four-byte length field. |

For typed input, the writer borrows names from the `Program`. It calculates the file layout from the table sizes, reserves the output buffer, and fills in row offsets as it appends the names. The returned `Artifact` remains readable after the input is dropped.

The [comparison test](../../src/object/tests.rs) places 514 names at one position, including eight- and nine-byte names, then compares the entire object with the frozen encoder’s output.

## Reading provenance

`Artifact.entries` returns input-order EntryId, Provenance and half-open ranges `[start, end)`. Locations are **section-relative offsets in the generated Object**, not file offsets or linked addresses.

- One OriginId can cover several disjoint ranges; one instruction can carry several OriginIds.
- Synthetic is explicit and may coexist with OriginIds. Empty origin sets require Synthetic; duplicate IDs are rejected.
- Labels, markers, empty data and zero padding retain empty ranges. Section selections have no range.
- `references` records source EntryId, SymbolId, four-byte displacement field, addend and resolved/relocation kind. Addends are measured from the field start and include trailing immediates.
- Assembly comments include EntryId, OriginId and Synthetic. External assemblers may change branch lengths or padding; do not apply our Object mappings to their outputs.

Changing only valid provenance leaves the entire Object identical. Rendering/encoding does not mutate input, and mappings expose no execution-control API. Mapping back to Cerune NodeId, SourceId and Span is the caller's responsibility.

## Execution example and validation

`examples/program.rs` constructs a Program printing the same line three times through a normal call, tail jump and conditional external branch. The example explicitly chooses ABI argument registers and stack allocation.

```sh
cargo run --example program -- x86_64-unknown-linux-gnu target/program-linux
clang -fPIE -pie target/program-linux/program.o -o target/program-linux/from-object
clang -fPIE -pie target/program-linux/program.s -o target/program-linux/from-asm
./target/program-linux/from-object
./target/program-linux/from-asm
```

On Windows, select `x86_64-pc-windows-msvc` and link `program.o` and `program.s` separately with a matching clang/linker. The example also writes `origins.txt`, a debug display rather than a stable interchange format.

`SASHIMI_TEST_CLANG=clang cargo test --all-targets` enables external link/run comparisons. In PowerShell first set `$env:SASHIMI_TEST_CLANG = 'clang'`. Without the variable, the test reports the comparison was not run. CI sets it on both Windows and Linux; tool failures are not skipped.

Unit tests check object equality with the frozen extraction on both targets, all branches, relocation records, trailing immediates, provenance invariance, empty ranges, alignment headers and invalid input. Fixture hashes remain unchanged.

## How Cerune uses the API

[Since the migration](https://github.com/Cerune-Lang/Cerune/pull/191), Cerune builds a typed `Program` from LIR and uses it for assembly and object output. The [instruction tests](../../src/typed/tests.rs) cover indirect calls through 64-bit general-purpose registers, used for operations such as Windows file access.

Future work includes arbitrary sections, pointer relocations in data, indirect jumps, TLS, dynamic linking, linked-address mappings, API stability and a CLI. The caller chooses and runs the external linker.
