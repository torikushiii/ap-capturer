[English](README.md) | 日本語

# AP Capture ってなに？

Azure Promilia（JPサーバー）のキボを、ログイン時の通信からまるっと読み取って
JSON に書き出すツールだよ。ボタン一発で、持ってるキボ全員のレベル・スキル・
遺伝子・才能・作業適性、種族ごとの数、ついでにアイテムの所持数まで出せる。

ゲーム本体やゲームのファイルには一切さわらないよ。起動している間だけ、
WinDivert を使ってゲームの UDP 32001 の通信を中継して、ログイン時にサーバーから
届くデータを読んでるだけ。

# 使いかた

- `AP-Capture-win64.zip` をダウンロードして、好きなフォルダに展開してね。
  `resources\` フォルダは `ap-capture.exe` と同じ場所に置いたままにしてね
  （中に通信キャプチャ用の WinDivert ドライバが入ってるよ）
- `ap-capture.exe` を起動して、UAC の確認が出たら「はい」。管理者権限は
  アプリが自分でお願いしてくるよ（WinDivert は管理者じゃないと動かないので）
- **Start listener** をクリック
- ゲームがもう起動してたら、一回閉じるかタイトル画面に戻ってね
- ゲームを起動してログイン → ワールドに入る。ステータス欄でキボの数が増えて
  いくのが見えるはず
- 施設で働いてるキボはログインから数分遅れて届くことがあるよ。ステータス欄が
  **「…including all N working at buildings」** になるまで待ってね
- **Copy JSON** でクリップボードにコピー、**Export JSON** でファイルに保存
- 終わったら **Stop**

## うまくいかないとき

- **何も取れない** → ログインする *前* に listener を起動しておく必要があるよ。
  見てないログインの通信は読めないので、タイトルに戻ってログインし直してね
- **Access denied と出る** → 管理者で動いてないよ（UAC で「いいえ」を押した
  かも）
- **Stop したらゲームが再接続した** → 仕様だよ。listener がログイン時の暗号鍵を
  中継用に差し替えてるから、止めるとゲームとサーバーが直接話せなくなって、
  一回だけ再ログインが走るんだ。そのまま遊べるよ
- **Stop のあと、もう一回使いたい** → ゲームにログインし直してから listener を
  起動してね
- UDP 32001 をキャプチャするツールは同時にひとつしか動かせないよ。他の
  キャプチャツールや、別の AP Capture のウィンドウは閉じておいてね
- exe に署名がないので Windows SmartScreen が警告を出すことがあるよ。
  信用できるビルドのときだけ「詳細情報」→「実行」で進めてね

# 出力される JSON

ひとつの JSON ファイルに全部入ってるよ。

- `promilia.petIndividuals`：キボ1体ごとの行（GUID がキー）
  - `grade`：総合スコア（カードに出てる数字）
  - `aptitude`：レーダーの評価（F〜SSS）。HP・攻撃・防御・会心率・
    ブレイク値・EX パワーの6つ
  - `species`：知ってる種族なら和名・農場サイズ・作業適性の範囲も付くよ
- `promilia.speciesCounts`：種族ごとの頭数
- `promilia.items`：アイテムの所持数（`{ config_id, count }`、同じアイテムが
  複数スタックにあっても合計済み）
- `promilia.currencies`：通貨の所持数（`{ id, count }`）
- `coverage`：どこまで取れたか
  - `petIndividuals.workingPets.pendingGuids` が空なら、施設で働いてるキボも
    全員そろってる
  - `petIndividuals.complete` はいつも `false`。ゲーム側が「キボを何体持ってるか」
    を教えてくれないからだよ
  - `items.complete` が `true` ならアイテムは全部見えてる（載ってないアイテムは
    0 個ってこと）

# 注意

ゲームのバージョンに合わせて作ってるので、アップデートで通信の仕様が変わると
たぶん動かなくなるよ。自分のアカウント用の非公式ツールで、運営とは一切関係
ないよ。使うのは自己責任でお願いね。

# ビルドするなら

必要なもの：

- Windows 10/11 x64
- Rust 1.95 以上（`x86_64-pc-windows-msvc`）
- Visual Studio か Visual Studio Build Tools（「C++ によるデスクトップ開発」と
  Windows SDK）

```powershell
cargo build --release --locked
```

`target\release\` に `ap-capture.exe`（ウィンドウ版）と `kibo.exe`（コンソール版：
`replay` / `live` / `listen`）ができるよ。`resources\` を横にコピーしてね。
リリース版の `ap-capture.exe` は起動時に管理者権限を求めるようになってるけど、
デバッグ版はそうじゃないので、`cargo run --locked --bin ap-capture` は
管理者のターミナルから実行してね。

# クレジット

WinDivert 2.2.0 by basil00（LGPL-3.0）。`resources/LICENSE` と
`resources/THIRD-PARTY-NOTICES.md` を見てね。
