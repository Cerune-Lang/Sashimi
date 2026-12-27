# 型付きProgram API

[English](typed-program.en.md)

[全体設計](typed-assembly.ja.md)の段階2です。同じ `Program` からASM、ELF64/COFF Object、出自対応表を作ります。Object生成はASM文字列やパーサーを経由しません。命令選択・ABI・runtimeは呼出し元が決めます。

## 入力と結果

| API・値 | 契約 |
| --- | --- |
| `Program::new(Target)` | Linux GNU／Windows MSVCのx86-64を明示。実行中OSから選ばない |
| `declare(name, Linkage)` | Program内のSymbolIdを返す。Local／Globalは一度だけ定義必須、Externalは定義禁止 |
| `push(EntryKind, Provenance)` | 入力順のEntryIdを返す。Section／Label／Instruction／Data／CString／Data32／Data64／Align／Marker |
| `Operand::Symbol`／`RipRelative` | 明示したシンボルへの分岐／RIP相対参照。文字列から意味を推測しない |
| `Operand::GotPcRelative` | Linux x86-64 で外部シンボルのアドレスを GOT から読み込む |
| `assemble_program(&Program)` | Objectと項目・シンボル・参照の位置を返す |
| `render_asm(&Program)` | 同じ入力を検証し、targetに適したAT&T形式ASMを返す |
| `ProgramDiagnostic` | Validate／Encode／Resolve／Objectの段階、理由、関連EntryId・OriginId・SymbolId |

IDは各入力配列の番号です。別Program間や配列を編集した前後の同一性は保証しません。シンボル宣言はシンボル表に属し、EntryIdは付けません。外部宣言の位置は `None`、定義の位置はセクションとオフセットです。

シンボル名は `[A-Za-z_.][A-Za-z0-9_.]*`（単独の `.` を除く）です。重複名、不正ID、未定義の内部シンボル、外部シンボルの定義、データへの分岐を拒否します。`cerune_`／`.L` の接頭辞に特別な意味はありません。

## 配置と再配置

| 対象 | 実装 |
| --- | --- |
| セクション | Text／ReadOnlyData／Data。ラベル・命令・データ・整列・Markerの前に明示選択が必要 |
| データ | 生バイトを保持。NUL追加、改行変換、Unicode正規化なし。空Dataセクションも保持 |
| CString | UTF-8 の末尾に NUL を1個足します。途中の NUL と改行を含めて元のバイトを保ちます。 |
| Data32／Data64 | u32／u64のビット列を4／8バイトのlittle-endianで保持し、ASMは.long／.quadで幅を表示。値変換・暗黙の整列なし。浮動小数の意味は呼出し元が持つ |
| Align | 2の冪の指数。ELFは0〜16、COFFは0〜13。Textは0x90、他は0で埋め、Objectのセクション整列にも反映。Objectの最小整列は16バイト |
| 分岐 | call、jmp、16条件のjcc。固定の32bit変位で符号化し、Text内参照は直接解決。短い分岐への最適化なし |
| ELF | 外部分岐は PLT32（`@PLT`）、他セクションや外部データへの直接参照は PC32、外部シンボルのアドレス取得は GOTPCREL |
| COFF | 未解決参照はREL32。命令末尾の即値を含めたaddendを反映 |
| int | 現行エンコーダと同じ `int $0x29` のみ |

`CString` の ASM 表示では ASCII の書式文字列に `.asciz` を使います。途中の NUL、ASCII 以外の文字、LF 以外の制御文字がある場合は `.byte` で各バイトを示します。

同じ `Program` の `Text` にある定義への参照は、公開属性が `Global` の場合もその定義を使って解決します。

旧 `assemble(&str, Target)` から外部の関数へ `jmp` すると、ELF では PC32 を使います。型付きの `Program` から生成した ELF では PLT32 を使い、PIE としてリンクして実行するところまで試験しています。

### Linux で外部シンボルのアドレスを読む

位置独立実行ファイル（PIE）で外部変数 `stderr` を使う例です。呼出し元で `stderr` を `Linkage::External` と宣言し、`Opcode::Mov64` の転送元に `Operand::GotPcRelative(id)`、転送先に64ビット汎用レジスタを指定します。

```asm
movq stderr@GOTPCREL(%rip), %r11
movq 0(%r11), %rsi
```

1行目はグローバルオフセットテーブル（GOT）から変数のアドレス `&stderr` を読みます。2行目はそのアドレスから `stderr` の値（`FILE *`）を読みます。[Linux の実行試験](../../tests/program_native.rs)では、この値を `fputc` に渡し、直接生成した Object と ASM からリンクした両方の実行ファイルで標準エラー出力に `A` が届くことを確認します。

外部関数をコールバックとして渡すときは、1行目で取得した関数のアドレスを引数に使います。

Sashimi は1行目の4バイトの変位に `R_X86_64_GOTPCREL`（種別9、加数 −4）を記録します。`Artifact.references` の `ReferenceKind::ElfGotPcRel` から命令、シンボル、変位の位置を追えます。`Operand::RipRelative` で外部変数を直接参照すると従来どおり PC32 になり、PIE で使えるかはリンカと配置に依存します。

この指定は Linux x86-64 向けの型付き `Program` 専用です。COFF、内部定義、他の命令や転送方向では `Phase::Validate` で対象を報告します。シンボルを含む命令は `assemble_program` または `render_asm` に渡します。

### リンカが参照するシンボル番号

[再配置の試験](../../src/object/tests.rs)には、データの位置を読む命令と外部関数 `api` を2回呼ぶ命令があります。現在の Sashimi はローカルな名前を先に置き、その後に公開名と外部名を置きます。各グループを名前順に並べ、参照先を二分探索します。

| シンボル | 定義 | ELF の番号 | COFF の番号 |
| --- | --- | ---: | ---: |
| `middle` | ローカルのデータ | 1 | 0 |
| `zebra` | ローカルのデータ | 2 | 1 |
| `api` | 外部関数 | 3 | 2 |
| `apple` | 公開データ | 4 | 3 |

ELF は先頭の0番を空の項目に使います。例えば `api` の呼出し2か所には、どちらも ELF なら3番、COFF なら2番を記録します。

出力に必要な領域を確保する前に、エンコーダは各形式で記録できる番号と位置を確認します。

- [ELF64 の再配置](https://gabi.xinuos.com/elf/06-reloc.html)では、最後のシンボル番号と、[シンボル表の `sh_info`](https://gabi.xinuos.com/elf/03-sheader.html) に書く「ローカル名の個数 + 1」がそれぞれ32ビットに収まるかを調べます。
- [COFF](https://learn.microsoft.com/en-us/windows/win32/debug/pe-format) ではヘッダー、各セクション、再配置、シンボル表、文字列表を合計し、ファイルの長さを最大 4,294,967,295 バイトとしています。再配置は最大 65,535 件です。

どちらの形式でも各セクションは最大 2,147,483,647 バイトです。実際に出力できる大きさは空きメモリにも依存します。[回帰試験](../../src/object/tests.rs)ではローカル名を100万件並べ、その直後の外部関数を呼び出す再配置が ELF64 で 1,000,001 番、COFF で 1,000,000 番を指すことを確認します。

### 同じ位置にある名前を保存する

1つの命令にソースの名前と MIR の名前が付くことがあります。両方の名前から命令を探せるように、同じ位置を指す名前も1件ずつ表に残します。

| 形式 | シンボル1件 | 名前の置き場所 |
| --- | ---: | --- |
| ELF64 | 24バイト | `.strtab` の先頭を NUL にして、各行には名前の開始位置を32ビットで記録します。 |
| COFF | 18バイト | 8バイトまでは行の中に書きます。9バイト以上なら文字列表へ置き、表の長さを記した先頭4バイトも含めて位置を数えます。 |

型付きの入力では、書き出しが終わるまで `Program` が持つ名前を参照します。各表の長さからファイルの配置を計算して出力用の領域を確保し、名前を末尾に追加しながら対応する行に位置を記録します。返された `Artifact` は入力を破棄した後でも読めます。

[比較試験](../../src/object/tests.rs)では同じ位置に514件の名前を付け、8バイトと9バイトの名前を含む Object 全体を移行時のエンコーダの出力と照合します。

## 出自の読み方

`Artifact.entries` は入力順のEntryId・Provenance・半開区間 `[start, end)` を返します。位置は**生成Objectのセクション内オフセット**です。ファイル内位置やリンク後アドレスではありません。

- 1つのOriginIdから非連続の複数範囲、1つの命令から複数OriginIdを保持します。
- Syntheticは明示します。OriginIdとの併用も可能です。空のOrigin集合はSyntheticが必須、重複IDは拒否します。
- Label・Marker・空Data・padding 0は空区間を持ちます。Section切替は範囲なしです。
- `references` は参照元EntryId、SymbolId、4バイトの変位フィールド、addend、解決／再配置種別を持ちます。addendはフィールド先頭から数え、後続即値がある場合も含みます。
- ASM表示にはEntryId・OriginId・Syntheticのコメントを付けます。外部アセンブラは分岐長やpaddingを変え得るため、Objectの対応表を外部生成物へ流用しません。

有効なProvenanceだけを変更しても、Object全体は一致します。表示・符号化は入力を変更せず、対応表から実行を制御するAPIもありません。CeruneのNodeId・SourceId・Spanへの変換は呼出し元の責務です。

## 実行例と検証

`examples/program.rs` は通常call・末尾jmp・条件付き外部分岐で同じ文字列を3回表示するProgramを構築します。ABIの引数レジスタ・スタック確保は例の中で明示しています。

```sh
cargo run --example program -- x86_64-unknown-linux-gnu target/program-linux
clang -fPIE -pie target/program-linux/program.o -o target/program-linux/from-object
clang -fPIE -pie target/program-linux/program.s -o target/program-linux/from-asm
./target/program-linux/from-object
./target/program-linux/from-asm
```

Windowsではtargetを `x86_64-pc-windows-msvc` にし、対応するclang/linkerで `program.o` と `program.s` をそれぞれリンクします。例は `origins.txt` も保存します。このファイルはデバッグ表示であり、安定した交換形式ではありません。

`SASHIMI_TEST_CLANG=clang cargo test --all-targets` は外部リンク・実行比較も行います。PowerShellでは先に `$env:SASHIMI_TEST_CLANG = 'clang'` を設定します。変数がない場合は比較未実施を表示します。CIはWindows/Linuxとも設定し、ツール失敗をスキップしません。

単体テストでは両targetの原本とのObject比較、全分岐、再配置レコード、後続即値、出自の不変性、空区間、整列ヘッダ、異常入力を検証します。固定fixtureのハッシュも維持します。

## Cerune からの利用

[移行後の Cerune](https://github.com/Cerune-Lang/Cerune/pull/191) は LIR から型付きの `Program` を作り、同じ入力で ASM と Object を生成します。Windows のファイル操作などで使う64ビット汎用レジスタ経由の間接呼出しは、[命令と出力の試験](../../src/typed/tests.rs)で確かめます。

任意のセクション、データ内ポインタの再配置、間接ジャンプ、TLS、動的リンク、リンク後のアドレス対応、公開 API の安定化、CLI は今後の課題です。外部リンカの選択と実行は呼出し元が担当します。
