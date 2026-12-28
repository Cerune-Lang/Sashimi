# Sashimi

**命令の生成からObjectのバイト位置まで追える、Rust製の小さなx86-64アセンブラ。**

[English](README.en.md)

Sashimiは、型付きの命令・シンボル・データから、アセンブリ表示とELF64／COFFオブジェクトを生成するライブラリです。入力に付けた`OriginId`と、生成した命令・データの**セクション内バイト範囲**を対応付けられます。

もともとは[Cerune](https://github.com/Cerune-Lang/Cerune)のNativeコード生成から切り出したものですが、特定の言語のIRやABIには依存しません。外部crateへの依存もありません。

> **開発状況：実験段階・API未安定。** x86-64 Linux（ELF64）とWindows（COFF）を対象とします。汎用GNU assemblerの代替、リンカ、JIT、実行環境ではありません。crates.ioには未公開です。

## できること

- **型付き命令の直接符号化** — `Opcode`、`Register`、`Operand`などから機械語バイト列を生成。ASM文字列の組み立て・再解析は不要です。
- **同じ`Program`からASMとObjectを生成** — 命令、ラベル、シンボル、データ、整列、参照を構造化し、AT&T形式のASM表示とELF64／COFFのObjectを出力します。
- **出自と生成位置の対応** — `OriginId`から命令・データのセクション内範囲を追跡。バイトを生成しない`Marker`、合成された項目、再配置参照も区別できます。
- **明示的なターゲットと診断** — Linux GNU／Windows MSVCのx86-64を指定。無効なオペランド、参照、配置などを検証し、問題の項目や出自を診断に残します。
- **既存ASM入力との互換入口** — Ceruneが使用していた限定的なGNU形式ASMを`assemble(&str, Target)`で処理できます。

```text
呼出し元（命令選択・ABI・runtime・ソース位置を管理）
                         |
             型付きProgram + OriginId
                         |
             +-----------+-----------+
             |                       |
        render_asm()           assemble_program()
             |                       |
         ASM表示             ELF64 / COFF Object
                                     + 出自・シンボル・参照の対応表
```

Sashimiが担当するのは、**命令・オペランドの検証、符号化、配置、再配置とObject出力**です。命令選択や呼出規約の決定、ソース位置と`OriginId`の対応付け、リンク・実行は呼出し元が行います。

## 試してみる

Rust環境でリポジトリを取得し、同梱の例を実行できます。

```sh
git clone https://github.com/Cerune-Lang/Sashimi.git
cd Sashimi

# 型付きの単一命令をASMと機械語バイト列で表示
cargo run --example typed

# 型付きProgramからObject・ASM・出自情報を生成（Linux x86-64）
cargo run --example program -- x86_64-unknown-linux-gnu target/program-linux
```

2つ目の例は`program.o`、`program.s`、`origins.txt`を出力します。LinuxではClangで両生成物をそれぞれリンクし、実行結果を比較できます。

```sh
clang -fPIE -pie target/program-linux/program.o -o target/program-linux/from-object
clang -fPIE -pie target/program-linux/program.s -o target/program-linux/from-asm
./target/program-linux/from-object
./target/program-linux/from-asm
```

Windowsは`x86_64-pc-windows-msvc`を指定し、対応するツールチェーンでリンクしてください。**Sashimi自体にリンク処理やCLIはありません**。上記はリポジトリ同梱のRust exampleです。

### Rustから使う

まだ公開crateではありません。Git依存として組み込めます。再現性が必要な場合は特定コミットへの固定を推奨します。

```toml
[dependencies]
sashimi-assembler = { git = "https://github.com/Cerune-Lang/Sashimi.git" }
```

型付き`Program`で「42を返す」x86-64の命令を作り、**同じ入力からASMとObjectを生成し、機械語の位置を確認する**最小例です。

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

生成されるASMの主要部分は次の2命令です（実際の出力にはシンボルや出自の注釈も付きます）。

```asm
movabsq $42, %rax
retq
```

`movabsq`の機械語は`48 b8 2a 00 00 00 00 00 00 00`（10バイト）。呼出し元が付けた`OriginId(7)`は、この命令の**`.text`セクション内の`[0, 10)`**に対応します。`retq`は合成項目（`synthetic`）として別に記録されます。

`artifact.entries`に入るのは、**Sashimiが生成したObjectのセクション内オフセット**です。Objectファイル内の絶対位置やリンク後アドレスではありません。単一命令だけを扱う[`typed` API](docs/design/typed-instructions.ja.md)と、分岐・再配置を含む[`examples/program.rs`](examples/program.rs)も参照してください。


## Ceruneで機械語を作る

[移植計画 #2](https://github.com/Cerune-Lang/Sashimi/issues/2)の最初の例です。[x64.ceru](cerune/x64.ceru) に命令とレジスタ番号を渡すと、`encode` が1命令分のバイト列を返します。[Ribuné](https://github.com/Cerune-Lang/Ribune) が整数の計算や分岐に使う命令を試せます。

| 入力 | 機械語（16進） | 読み方 |
| --- | --- | --- |
| `movabsq $5, %r10` | `49 ba 05 00 00 00 00 00 00 00` | 5を下位バイトから8バイトで表し、r10に入れる |
| `addq %r10, %rax` | `4c 01 d0` | raxにr10を足す |
| `subq %rax, %r10` | `49 29 c2` | r10からraxを引く |
| `imulq %r10, %rax` | `49 0f af c2` | rax と r10 の符号付き積の下位64ビットを rax に入れる |
| `xorl %edx, %edx` | `31 d2` | edx 同士の排他的論理和を取り、rdx 全体を 0 にする |
| `cmpq $-1, %r10` | `49 83 fa ff` | 除数の r10 を −1 と比較し、結果をフラグに残す |
| `cqto` | `48 99` | rax の符号ビットで rdx を埋め、128ビットの被除数を用意する |
| `idivq %r10` | `49 f7 fa` | rdx と rax をつないだ符号付き整数を r10 で割り、商を rax、余りを rdx に入れる |
| `movq %rdx, %rax` | `48 89 d0` | rdx の余りを戻り値用の rax に写す |
| `movq %rax, 32(%rsp)` | `48 89 44 24 20` | スタック上の変数にraxの値を保存する |
| `movq 128(%rsp), %r10` | `4c 8b 94 24 80 00 00 00` | スタック上の変数をr10に読み出す |
| `cmpq %r10, %rax` | `4c 39 d0` | rax と r10 を比較し、結果をフラグに残す |
| `setl %al` | `0f 9c c0` | 符号付きで rax が小さければ al に 1、ほかは 0 を入れる |
| `movzbq %al, %rax` | `48 0f b6 c0` | al の値を rax の下位 8 ビットに残し、上位を 0 で埋める |
| `testq %rax, %rax` | `48 85 c0` | rax が 0 かを調べる |
| `retq` | `c3` | 呼出し元に戻る |

乗算にはレジスタを2本指定する `SignedMul64` を使います。割り算では `SignExtendRax` で被除数を用意し、`SignedDiv64` で商と余りを求めます。除数が 0 のときと、`i64` の最小値を −1 で割るときは、CPU が例外を起こすため、[Ribuné](https://github.com/Cerune-Lang/Ribune/blob/ae38da60006c3e05b18f8e0aa4412a9f87c8a31e/src/x64.ceru) は先にこの2つを調べます。

たとえば、−1 で割った余りは常に 0 です。Ribuné が出力する余りの計算を Sashimi で表すには、まず `Xor32 { src: 2u8, dst: 2u8 }` で rdx に 0 を用意します。続いて `CmpImm8To64 { value: -1, dst: 10u8 }` で除数を調べ、−1 なら割り算を飛ばします。最後に `Mov64 { src: 2u8, dst: 0u8 }` で rdx の余りを rax に写します。

`cmpq` の即値は、CPU が符号を保って64ビットに広げます。呼出し側は値の範囲と必要な命令長に合わせて形式を選べます。

| 命令 | 即値の範囲 | `cmpq $-1, %r10` の機械語（16進） |
| --- | --- | --- |
| `CmpImm8To64` | `i8`（−128〜127） | `49 83 fa ff`（4バイト） |
| `CmpImm64` | `i32`（−2,147,483,648〜2,147,483,647） | `49 81 fa ff ff ff ff`（7バイト） |

[Rust 版](src/typed.rs) の `Opcode::Cmp64` に `Operand::Immediate` と64ビットレジスタを渡すと、`CmpImm64` と同じ7バイトになります。

`Test32` は2本のレジスタの下位32ビットを使ってフラグを更新します。Ribuné は表示後に `testl %eax, %eax`（`85 c0`）、関数から戻った後に `testl %edx, %edx`（`85 d2`）で失敗の有無を調べます。8〜15番のレジスタを使うときだけ先頭に REX を付けます。

`Set8`、`JumpIf8`、`JumpIf32` は同じ9通りの条件を使います。等しい・等しくない、符号付きの大小4通り、符号なしの「より大きい」「以上」、符号付きの桁あふれです。8 ビットの番号 4〜7 は spl、bpl、sil、dil に対応します。たとえば `sete %spl` の先頭には `40` が必要です。これが抜けると書込み先が ah に変わります。

呼出し側は命令を選び、その命令の直後から飛び先までのバイト数を `displacement` に渡します。たとえば位置100から112へ飛ぶとき、`Jump8` なら 112 − 102 で `10`、`Jump32` なら 112 − 105 で `7` を指定します。

| 命令 | 変位の型 | 命令のバイト数 |
| --- | --- | ---: |
| `Jump8`、`JumpIf8` | `i8` | 2 |
| `Jump32`、`Call32` | `i32` | 5 |
| `JumpIf32` | `i32` | 6 |

レジスタ番号は0〜15です。範囲外なら `InvalidRegister` が最初の不正な番号を返します。2つのレジスタを使う命令は、先に書いたオペランドから調べます。[外部参照の例](cerune/object_pair.ceru)では、呼出し先をリンク時に決めます。

`Load64` と `Store64` は、基点のレジスタに符号付き32ビットの変位を加えた位置を使います。たとえば `32(%rsp)` はrspの値から32バイト先です。変位が−128〜127なら1バイト、範囲外なら4バイトで記録します。変位0はrbpとr13のときだけ1バイト残します。

#### 文字列から1バイト読む例

Ribuné の `i64(text[index])` では、r10 が指す先頭8バイトに本文の長さがあり、rax に 0 から数えた添字が入ります。次の表は分岐の前後で使う命令です。

| 判定・操作 | 命令 | アセンブリ | 機械語（16進） |
| --- | --- | --- | --- |
| 添字とバイト数を比較する | `CmpLoad64` | `cmpq (%r10), %rax` | `49 3b 02` |
| 範囲内なら本文の1バイトを読み、上位を 0 で埋める | `MovzxIndexed8To64` | `movzbq 8(%r10,%rax), %rax` | `49 0f b6 44 02 08` |
| 範囲外なら −1 を入れる | `MovImm32To64` | `movq $-1, %rax` | `48 c7 c0 ff ff ff ff` |
| 結果を符号なしで 255 と比較し、範囲外を検出する | `CmpRaxImm32` | `cmpq $255, %rax` | `48 3d ff 00 00 00` |

`MovzxIndexed8To64` は基点、添字、書込み先の順にレジスタを調べます。添字に使えるのは rsp（4番）を除く15本です。r12（12番）は REX.X ビットで識別します。`CmpRaxImm32` は rax 専用で、値が1バイトに収まる場合も命令長は6バイトです。

#### 手元で検査する

リポジトリのルートでCerune v0.12.0を使います。[テスト](cerune/encoding.ceru)は上の例や不正入力を検査します。

[命令の検査](cerune/corpus.ceru)では、16本のレジスタと9通りの条件を使い、6,848命令からオペランドを読み戻します。最後の組には、`i8`・`i32` の最小値と最大値を含む149件のジャンプと呼出しがあります。`project test` で4組を HIR・MIR・SSA・VM で実行し、順に8,113、8,140、8,213、8,937バイトを確認します。

`cerune run cerune/corpus.ceru` は合計の33,403バイトを表示します。`--dump` は1命令ずつ出力します。1組だけ調べるときは `--dump` の前に `0-3`、`4-7`、`8-11`、`12-15` のいずれかを指定します。

```sh
cerune check cerune/x64.ceru
cerune check cerune/labels.ceru
cerune project test --manifest Cerune.toml --tests Cerune.test.toml --allow-read .
cerune run cerune/corpus.ceru -- --dump
cerune run cerune/corpus.ceru -- 4-7 --dump
```

### ラベルを使って分岐先を指定する

[labels.ceru](cerune/labels.ceru) の `assemble(borrow items)` に、位置を示す `Label`、命令を置く `Emit`、ラベルを指す分岐や呼出し `To` を順に渡します。ラベル番号には 0 から項目数より 1 小さい値までを使えます。

[実行例](cerune/label_tests.ceru) の先頭では、位置 0 のジャンプが位置 28 を指します。次の命令は位置 2 から始まるので、距離は 26 です。機械語は `eb 1a` になります。戻り値の `offsets[i]` から `offsets[i + 1]` の直前までが項目 `i` のバイト列です。ラベルでは両方の値が同じです。

`Jump8` と `JumpIf8` で届く距離は −128〜127 バイトです。届かないときは `OutOfRange` が項目番号とラベル番号、必要な距離を返します。呼出し側で `Jump32` や `JumpIf32` を選び直せます。

### 2 つの Object を作ってリンクする

[Cerune v0.12.0](https://github.com/Cerune-Lang/Cerune/releases/tag/v0.12.0) の `std:bytes` を使います。下の `project plan` で新規作成の対象が 4 ファイルだけであることと、権限の SHA-256 を確認し、空の出力先を指定します。

```sh
cerune project check --manifest Cerune.toml --allow-read .
cerune project test --manifest Cerune.toml --tests Cerune.object.test.toml --allow-read .
cerune project plan object-pair --manifest Cerune.toml
mkdir -p target/pair
cerune project run object-pair --manifest Cerune.toml --allow-read . --permissions-sha256 af652a9fff2b49e8906ed4ea397be4a02f7f5867c2ebd47d4bf836ecbf8dc8b9 --file-root target/pair
```

[実行例](cerune/object_pair.ceru) の `first` は `main` から外部関数 `ribune_answer` にジャンプします。`second` がその関数を定義します。実行すると終了コードは 37 です。

| 対象 | リンクするコマンド | 位置 1 の参照を表す方法 |
| --- | --- | --- |
| Linux x86-64 | `clang target/pair/first.o target/pair/second.o -o target/pair/app` | ELF64 の PLT32、加数 −4 |
| Windows x86-64 | `clang target/pair/first.obj target/pair/second.obj -o target/pair/app.exe` | COFF の REL32、命令内の 4 バイトはゼロ |

[比較スクリプト](scripts/check-object-pair.sh)をリポジトリの先頭で `bash scripts/check-object-pair.sh` として実行します。Cerune v0.12.0、Bash、cmp、Rust、Clang を使います。HIR・MIR・SSA・VM が出力した4ファイルと表示、実行記録を照合し、Rust 版の出力とも比較します。最後に実行環境に合う2ファイルをリンクして終了コード 37 を確認します。

[Cerune #640](https://github.com/Cerune-Lang/Cerune/pull/640) を含む開発版を使うときは `bash scripts/check-object-pair.sh --images` で保存した IR と VM の再実行も加えられます。スクリプトが最初に表示する `target/` 以下のフォルダーに、ソースを含む保存ファイルと経路ごとの結果が残ります。

[object.ceru](cerune/object.ceru) の `emit` は、指定した形式で `.text` とシンボル、外部参照を書きます。各参照は書込み位置の順に並べ、重ならない 4 バイトをゼロで用意します。返る位置はファイル先頭からのバイト数です。例の表示はファイル名、`[命令の先頭, 再配置表の先頭, ファイルの長さ]`、入力順のシンボル行の位置です。`first.o` では `main` のシンボル行が位置 176、ジャンプの命令が位置 64 にあります。

## 対応範囲と制限

| 項目 | 現状 |
| --- | --- |
| ターゲット | Linux x86-64（ELF64）、Windows x86-64（COFF） |
| 入力 | 型付き命令／`Program`、およびCerune由来の限定的なGNU形式ASM |
| 生成物 | 命令バイト列、AT&T形式ASM、Object、セクション内の出自・シンボル・参照情報 |
| 実装済みの基本要素 | レジスタ・即値・メモリ、分岐・RIP相対参照、Text／ReadOnlyData／Data、整列・再配置 |
| 型付き `Program` | 64ビット汎用レジスタ経由の間接呼出し、Linux での外部シンボルのアドレス取得（`movq` と `@GOTPCREL`） |
| 今後の課題 | 汎用GNU assembler互換、任意セクション、間接ジャンプ、TLS、動的リンク、リンク後アドレスの追跡、安定API、CLI |

対応するOpcodeや各再配置の細部は[型付き命令API](docs/design/typed-instructions.ja.md)と[Program API](docs/design/typed-program.ja.md)を参照してください。

## 検証とCeruneでの利用

Windows／LinuxのCIでは、単体・ドキュメントテストに加え、ASMとObjectを外部ツールでリンクして実行比較します。旧実装から切り出したコードは[固定fixture](tests/fixtures/extraction/README.md)と`SOURCE_SNAPSHOT.json`で原本を保持し、移行時の比較基準にしています。

```sh
SASHIMI_TEST_CLANG=clang cargo test --all-targets
python3 scripts/verify_snapshot.py
```

PowerShellでは先に`$env:SASHIMI_TEST_CLANG = 'clang'`を設定してください。Clangを指定しないと外部リンク・実行比較はスキップされます。

Ceruneは、**NativeのLIRからSashimiの型付き`Program`を構築し、同じ入力からASMとObjectを生成する経路に移行済み**です（[Cerune PR #191](https://github.com/Cerune-Lang/Cerune/pull/191)）。移行では旧生成器とのObject一致やリンク後の動作を比較しています。これは移行前後の同等性確認であり、符号化器全体の正しさの証明ではありません。

## 設計・今後の計画

[文書一覧と日英ペア・リンク検査](docs/README.md)

- [型付き機械命令と生成位置の設計](docs/design/typed-assembly.ja.md)
- [型付き単一命令API](docs/design/typed-instructions.ja.md)
- [Program・Object・出自対応API](docs/design/typed-program.ja.md)
- [Cerune言語への段階的な移植構想（Issue #2）](https://github.com/Cerune-Lang/Sashimi/issues/2)

## ライセンス

このプロジェクトは **MIT OR Apache-2.0** のデュアルライセンスです。詳細は[MITライセンス](LICENSE-MIT)と[Apache-2.0ライセンス](LICENSE-APACHE)を参照してください。
