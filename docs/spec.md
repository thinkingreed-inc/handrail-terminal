# Handrail-Terminal 仕様書

作成日: 2026-11-30 / ステータス: **本体側（§9 の API・テーブル・画面）実装済み / アプリ本体（`thinkingreed-inc/handrail-terminal`）実装済み・未リリース**

## 本体側の実装

| 領域 | ファイル |
|---|---|
| テーブル | [src/db/schema.ts](../src/db/schema.ts)（`Device` 〜 `ExecutionRecord`）、`drizzle/0008_cool_sphinx.sql` |
| トークン（PKCE・ローテーション・失効） | [src/worker/auth/device-token.ts](../src/worker/auth/device-token.ts) |
| Bearer 認証・`ALLOWED_IPS` 連動 | [src/worker/auth/device-middleware.ts](../src/worker/auth/device-middleware.ts) |
| 承認・トークン・端末管理 | [src/worker/routes/devices.ts](../src/worker/routes/devices.ts) |
| 作業用 API（`/api/exec/*`） | [src/worker/routes/exec.ts](../src/worker/routes/exec.ts)、[src/worker/services/exec.ts](../src/worker/services/exec.ts) |
| 本体画面用（実行記録） | [src/worker/routes/executions.ts](../src/worker/routes/executions.ts)、`GET /api/procedures/:id/executions` |
| 画面 | [DeviceApprove.tsx](../src/client/pages/DeviceApprove.tsx)、[components/handrail/](../src/client/components/handrail/) |
| テスト | `src/worker/auth/__tests__/device-token.test.ts`、`src/worker/routes/__tests__/handrail.test.ts` |

仕様・契約からの差分:

- `GET /api/devices/approve/context`（Cookie）を追加した。承認画面に接続元 IP・TOTP の要否・端末数を出すため。
- `PATCH /api/exec/sessions/:id`（終了）は、終了済みでも 200 で同じセッションを返す（送信キューの再送に備えて冪等）。
- `PUT /api/exec/sessions/:id/log` は終了後 24 時間まで受け付ける（終了してからまとめて送るため）。手順の状態は問わない。
- ユーザー削除時は `Device` が cascade で消えるため、失効理由 `user_deleted` の行は残らない。

## アプリ側の実装

`thinkingreed-inc/handrail-terminal`（ローカルは `C:\Users\<ユーザー>\workspace\handrail-terminal`）。仕様書と API 契約の写しを `docs/` に置いている。

仕様からの差分・未対応:

- `.ssh/config` はファイル監視せず、「新しい端末」メニューを開くたびに読み直す（WSL と同じ扱いにそろえた）。
- SSH 先へのシェル統合の注入（§5.2 の 2、P5）は未実装。SSH 先は「▶実行」区切り（フォールバック）で動く。
- 全文ログの本体アップロード（§9.2 `PUT …/log`）は設定で選べるが、既定はオフ（未決事項 4 の結論待ち）。
- 実行記録の `startedAt` / `endedAt` は、出力が届いた時刻と区間の長さから求める（ログの相対時刻は `logOffset` に入れる）。
- zsh のシェル統合と Mac 版は、この PC では動作を確認できていない（CI の Mac ジョブでビルドとテストのみ確認）。

作業者が実際に打ち込んだコマンドとその出力を記録し、作業履歴アプリ（以下「本体」）の
手順書（Procedure / Step）に自動でアップロードするデスクトップアプリ **Handrail-Terminal** の仕様。
手順書という「手すり」につかまりながら安全に作業できる端末、という意味で名付ける。

ビルド・配布・自動アップデートの方式は **mark-shell（`junmt/mark-shell`）と同じ**にする（§12）。

## 0. 決定事項

| 項目 | 決定 |
|---|---|
| 名称 | **Handrail-Terminal**（識別子 `jp.co.thinkingreed.handrailterminal`、URL スキーム `handrail-terminal://`） |
| 実装言語 | **Rust** |
| 対象 OS | **Windows 10/11 と macOS（Apple Silicon / Intel）の両方を正式サポート** |
| GUI | **Tauri v2 + Svelte 5**（mark-shell と同じ構成）。PTY・ログ・SSH 連携・本体通信はすべて Rust 側 |
| 端末エミュレーション | WebView 内の **xterm.js 6**。PTY は Rust の `portable-pty`（Windows は ConPTY、macOS は openpty） |
| リポジトリ | **本体とは別の公開リポジトリ `thinkingreed-inc/handrail-terminal`**。理由は §12.1 |
| ビルド・配布 | **タグ push で GitHub Actions が Windows / Mac のインストーラーを作り GitHub Releases に公開**（§12） |
| 自動アップデート | **Tauri updater（署名つき）**。更新情報は Releases の `latest.json`（§12.4） |
| ログ形式 | **asciicast v2**（JSON Lines、タイムスタンプ付き）をセッション単位で **gzip** 圧縮 |
| 常時記録 | アプリで開いたセッションは**記録ボタンと無関係に常にローカル保存**する |
| 本体への送信 | **「記録」中のセッションだけ**。送信前に確認とマスキングを行う |
| 本体の認証 | ブラウザで承認（**ループバック + PKCE**、直近の再認証が必要）→ **短命のアクセストークン + 使い捨てのリフレッシュトークン**。トークンで呼べる API は許可リストのみ（§9.1） |
| キー入力の記録 | **記録しない**。出力（エコーバック含む）のみ記録する。パスワード等の流出を防ぐため |

### GUI 方式の比較（採用理由）

| 方式 | 長所 | 短所 |
|---|---|---|
| **Tauri + Svelte + xterm.js（採用）** | mark-shell の PTY・シェル列挙・WSL 連携・アップデート処理・リリース手順をそのまま流用できる。xterm.js は VS Code と同じ実装で端末互換性が高い。Windows / Mac を同じコードで出せる | WebView に依存（Windows は WebView2、Mac は WKWebView） |
| egui / iced + alacritty_terminal | 完全ネイティブ、単一バイナリ | 端末描画・IME・日本語幅・コピペを自前で詰める必要がありコストが大きい |
| 外部端末（Windows Terminal / Terminal.app）を操作 | 端末実装不要 | 出力の取得・赤バー表示・手順の同一ウィンドウ表示が実現できない |

## 1. 目的とスコープ

### 1.1 目的

- 手順書の各ステップと「実際に実行したコマンド・出力」を**対で残す**。現在は作業者が
  `Step.result` に手で貼っているものを自動化する。
- 手順書を見ながら、**同じウィンドウで**コマンドを実行できるようにする（コピペ事故・行飛ばしの防止）。
- 記録を忘れても、**ローカルには必ず証跡が残る**状態にする。

### 1.2 要件と対応する節

| # | 要件 | 節 |
|---|---|---|
| R1 | 作業手順と実際の実行内容が対になる | §5 |
| R2 | 作業手順を同じウィンドウで見ながら実施できる | §3 |
| R3 | 「実行」ボタンで実際のコンソールにコマンドを送って実行できる | §4 |
| R4 | ログの記録開始がボタンで簡単にできる | §6 |
| R5 | 記録中は上部に赤いバーが出る | §6.2 |
| R6 | 記録中以外もコンソールの内容が記録され、ローカルファイルとして残る | §7 |
| R7 | セッション毎に gzip でログが圧縮される | §7.2 |
| R8 | 不要なログは画面上から削除できる | §7.5 |
| R9 | WSL / PowerShell（Mac はローカル）の `.ssh` 配下と連携してログイン先を選択できる | §8 |
| R10 | Rust で実装する | §0, §11 |
| R11 | GitHub での自動ビルド | §12.2 |
| R12 | セットアップファイル（インストーラー）の提供 | §12.3 |
| R13 | 自動アップデート | §12.4 |
| R14 | Windows・Mac の両方に対応 | §2.1, 各節の OS 差分 |

### 1.3 非スコープ（今回は作らない）

- アプリからの**自動連続実行**（ステップを人の操作なしに次々流す）。実行は必ず 1 ステップずつボタンを押す。
- 本体側での**ブラウザ内ターミナル**（Worker から SSH 接続しない）。
- SSH 実装の内製（接続は OS の `ssh` コマンドに任せる。鍵・known_hosts の管理もしない）。
- セッションの画面共有・同時閲覧（将来検討）。
- 秘密鍵ファイルの読み取り。`.ssh` 配下は **`config` と `known_hosts` のホスト名だけ**を読む。
- Linux 版の配布（ビルドは通る構成に留める）。

## 2. 全体像

```
┌──────────────────── Handrail-Terminal (Tauri / Rust) ─────────────────────┐
│ WebView (Svelte)                                                           │
│  ┌──────────────┐  ┌──────────────────────────────────────────────┐        │
│  │ 手順パネル    │  │ ターミナル (xterm.js) ×タブ                    │        │
│  │ Step 一覧     │  │                                              │        │
│  │ [▶実行]       │  │                                              │        │
│  └──────┬───────┘  └───────────────▲──────────────────────────────┘        │
│         │ invoke                    │ event(出力)                           │
│ ────────┼───────────────────────────┼────────────────── Rust ───────────── │
│  ┌──────▼──────┐   ┌───────────────┴──┐   ┌─────────────┐  ┌────────────┐ │
│  │ CommandSender│──▶│ PtySession        │──▶│ LogWriter   │  │ SshCatalog │ │
│  └─────────────┘   │ (portable-pty)    │   │ .cast→.gz   │  │ .ssh/config│ │
│                    │ pwsh/wsl/zsh/ssh  │   └──────┬──────┘  └────────────┘ │
│                    └─────────┬─────────┘          │                       │
│                              │ Segmenter(区切り検出)│ LocalIndex(SQLite)    │
│                              ▼                    ▼                       │
│                       ExecutionRecord ──▶ Uploader ──HTTPS──▶ 本体 Worker   │
│  Updater ──HTTPS──▶ GitHub Releases (latest.json)                          │
└────────────────────────────────────────────────────────────────────────────┘
                                                    │
                                    /api/exec/* (Bearer token) ── D1 / R2
```

### 2.1 OS ごとの差分（一覧）

| 項目 | Windows | macOS |
|---|---|---|
| 起動できるシェル | PowerShell 7 / Windows PowerShell 5.1 / cmd / **WSL の各ディストリ** | ログインシェル（既定 zsh）/ bash / pwsh（入っていれば） |
| PTY | ConPTY | openpty |
| `.ssh` の読み取り元 | `%USERPROFILE%\.ssh` と **各 WSL ディストリの `~/.ssh`** | `~/.ssh` |
| ssh の実行 | `ssh.exe`（Windows OpenSSH）または `wsl.exe -d <distro> -- ssh` | `/usr/bin/ssh` |
| データの保存先 | `%LOCALAPPDATA%\Handrail-Terminal\` | `~/Library/Application Support/Handrail-Terminal/` |
| トークンの保存先 | Windows 資格情報マネージャー | macOS キーチェーン |
| 記録中の補助表示 | タスクバーアイコンに赤丸のオーバーレイ | Dock アイコンに `REC` バッジ |
| ショートカットの修飾キー | `Ctrl` | `Cmd` |
| インストーラー | `-setup.exe`（NSIS）/ `.msi` / `-portable.exe` | `_universal.dmg` |
| 自動アップデート | 対応（portable 版を除く） | 対応 |

## 3. 画面構成（R2）

### 3.1 メインウィンドウ

```
┌───────────────────────────────────────────────────────────────────────┐
│ ● 記録中  手順: 〇〇サーバ リリース作業  00:12:34   [一時停止] [記録終了] │ ← 赤バー（記録中のみ）
├───────────────────────────────────────────────────────────────────────┤
│ [手順を開く▼] [新しい端末▼(PowerShell/WSL/SSH…)] [ログ一覧] [設定]      │
├──────────────────────┬────────────────────────────────────────────────┤
│ 手順パネル (幅可変)    │ [web01 (ssh) ×] [PowerShell ×] [+]              │
│ ─────────────────     │                                                │
│ ✔ 1. バックアップ取得  │ $ sudo systemctl stop app                      │
│ ▶ 2. サービス停止      │ $ _                                            │
│    sudo systemctl ... │                                                │
│    [▶実行] [⎘貼付のみ] │                                                │
│    [✔完了] [⚠手順外]   │                                                │
│   3. デプロイ          │                                                │
│ ─────────────────     │                                                │
│ 変数: HOST=web01 …    │                                                │
│ 未割当の実行: 2 件     │                                                │
└──────────────────────┴────────────────────────────────────────────────┘
```

- 左に手順パネル、右にターミナル。境界はドラッグで幅変更、手順パネルは折りたたみ可能。
- 手順パネルは本体の `GET /api/exec/procedures/:id` を表示する（読み取り専用、本体と同じ `Step.command` /
  `description` / 変数 / 戻し手順）。ステップの**編集は本体で行う**。
- 現在のステップ（次に実行するもの）を強調し、実行済みは結果の要約（終了コード・所要時間）を表示する。
- ターミナルはタブで複数開ける。手順パネルの「実行」の送り先は**アクティブなタブ**。
- ステップごとに「送り先タブ」を固定することもできる（例: 2〜5 は web01、6 は db01）。
- Mac ではメニューバー（アプリ名・編集・表示・ウィンドウ）を標準の作法で用意する。

### 3.2 手順の選択

- 「手順を開く」で本体の手順一覧（ステータス `REVIEWED` / `IN_PROGRESS` を既定で絞り込み）から選ぶ。
- 本体の作業画面に「Handrail-Terminal で開く」ボタンを置き、カスタム URL スキーム
  `handrail-terminal://open?procedure=<id>` で起動・選択できるようにする（`tauri-plugin-deep-link`。Windows はインストーラーが、Mac は `Info.plist` が登録する）。
- 手順を開かずに端末だけ使うこともできる（その場合もローカルログは残る）。

### 3.3 ログ一覧画面

§7.5 を参照。

## 4. コマンド実行（R3）

### 4.1 操作

| ボタン | 動作 |
|---|---|
| **▶実行** | 変数を展開したコマンドをアクティブ端末に送り、末尾に改行を送って実行する |
| **⎘貼付のみ** | 改行を送らずに入力行に置く。作業者が確認・修正してから Enter を押す |
| **✔完了** | 実行結果を確認したうえでステップを完了にする（§5.4） |
| **⚠手順外** | 手順と異なるコマンドを実行した／する場合にイレギュラー扱いにする |

### 4.2 送信前チェック

1. **変数展開**: 本体の `Procedure.variables` を使い、手順書と同じ規則で展開する。未定義の変数が残る場合は実行させない。
2. **確認ダイアログ**を出す条件:
   - 本体の静的チェック（`src/lib/procedureLint.ts`）で危険コマンドと判定されるもの（`rm -rf`、`DROP`、`shutdown` 等）。
     判定ロジックは Rust に移植せず、**本体が `GET /api/exec/procedures/:id` に含めて返す静的チェック結果を使う**。
   - 送り先タブの接続先ホストが、ステップに想定ホスト（変数 `HOST` 等）がある場合にそれと一致しないとき。
   - 複数行コマンド。
3. ダイアログには「送り先タブ名・接続先・展開後コマンド」を表示する。

### 4.3 送信方法

- 送信は PTY への書き込みで行い、**ブラケットペースト**（`ESC[200~ … ESC[201~`）で囲む。
  シェルが対応していれば複数行でも途中で実行されない。対応していない場合は 1 行ずつ送る。
- `language` が `shell` 以外（`sql` 等）のステップも、文字列をそのまま送る（`mysql>` プロンプト内で使う想定）。
- 実行ボタンを押した時点で、ログに**ステップ開始マーカー**を書く（§5.2）。

## 5. 手順と実行内容の対応付け（R1）

### 5.1 用語

| 用語 | 意味 |
|---|---|
| ExecutionSession | 1 つの端末タブの開始〜終了。ローカルログ 1 ファイルに対応 |
| ExecutionRecord | 1 回のコマンド実行（コマンド・出力・終了コード・開始/終了時刻） |
| 割当 | ExecutionRecord を Step に結び付けること |

### 5.2 区切り（どこからどこまでが 1 コマンドの出力か）

精度の高い順に次を使う。

1. **シェル統合（OSC 133）**: ローカルのシェル（PowerShell / WSL の bash・zsh / Mac の zsh・bash）の起動時に、プロンプトに
   `OSC 133;A`（プロンプト開始）/ `;B`（入力開始）/ `;C`（実行開始）/ `;D;<exit>`（終了）を出させる
   スクリプトを注入する。コマンド文字列・終了コードを正確に取れる。ユーザーの設定ファイル（`.zshrc` 等）は書き換えず、
   起動引数・環境変数（`ZDOTDIR` 差し替え、`--rcfile`、`-NoExit -Command` 等）で読み込ませる。
2. **リモートへのシェル統合注入（任意）**: SSH 先でも 1 と同じ関数を `PROMPT_COMMAND` に設定する
   スニペットを、ログイン直後に送るオプション。サーバに痕跡（環境変数）を残すため**既定はオフ**。
3. **実行ボタン区切り（フォールバック）**: 「▶実行」押下時刻から、次の「▶実行」押下／「✔完了」押下／
   一定時間の無出力＋プロンプトらしき行（正規表現、設定可）までを 1 つの出力とする。終了コードは取れない。

Segmenter は PTY 出力ストリームを監視して ExecutionRecord を作る。ログファイル自体は区切りに関係なく
すべて記録する（区切り情報は asciicast のマーカーイベントとして書く。§7.3）。

**出力のテキスト化**: 端末 1 つにつき、同じ大きさの仮想端末（`vt100` クレート）を 1 つ持ち、出力をすべて通して
実際の画面と同じ状態を保つ。区間はコマンドが始まったときのカーソル位置から取り、「画面の上へ流れた行 + 最後に
画面に残った内容」をテキストにする。Windows では WSL も含めて出力が ConPTY を通り、文字が絶対位置や桁送り
（空白の代わり）で置かれるため、こうしないと読める内容にならない。

- **全画面アプリ（代替画面。Windows の claude、vim など）**: 端末のスクロールバックがないため、前の画面と今の画面を
  比べて上へずれた行を拾い、会話などが画面の外へ流れても残す。一度に画面より多く流れて位置が合わないときは、
  0.3 秒以上表示されていた前の画面の内容（下の入力欄・状態表示を除く）を残す。終わった後も、入った位置に差し込む。
- 3 行以上続く空行は 1 行にまとめる。長い出力は先頭 128KB と末尾 896KB を残して間を省略する。

**長く動き続けるコマンド（claude・ssh など）**: 区間はコマンドが終わるまで閉じないため、次のときはその時点までの
内容を区間として切り出して記録する（`partial`）。コマンドはそのまま動き続け、続きは次の区間（`continued`）になり、
前の部分と同じステップに割当てる。続きには、切り出したときのまま画面に残っている行は入れない。
bash はコマンド文字列を終わってから送るので、それまでは打った行をコマンド名にする。

- 「✔完了」「⚠手順外」を押したとき（送り先の端末。手で打ったコマンドなら押したステップに割当てる）。
  PowerShell（実行開始の印 C を出さない）では、Enter の後（2 行目がある）なら実行中とみなす
- 「記録終了」を押したとき（記録中のすべての端末）
- 端末が終了したとき

### 5.3 割当ルール

- 「▶実行」で送ったコマンドの ExecutionRecord は、**そのステップに自動割当**する。
- 作業者が手で打ったコマンド（ボタンを使わなかったもの）は、記録中なら**「未割当の実行」**として手順パネルに溜まる。
  作業者はドラッグ＆ドロップまたはメニューで任意のステップに割当てるか、「手順外作業」にする。
- 割当済みのコマンドが `Step.command`（変数展開後・前後空白除去）と一致しない場合は**差分あり**として表示し、
  完了時にイレギュラー登録を提案する（本体の `irregularCommand` / `irregularNote` に入る）。
- 1 ステップに複数の ExecutionRecord を割当ててよい（再実行・確認コマンドなど）。

### 5.4 本体への反映

ステップの「✔完了」で次を本体に送る。

| 本体の項目 | 値 |
|---|---|
| `Step.result` | 割当てた ExecutionRecord の出力（マスキング後、上限 64KB。超えた分は先頭と末尾を残して間を省略表記し、全量は R2 のログ参照） |
| `Step.isCompleted` / `executedBy` / `executedAt` | 既存の完了 API と同じ扱い |
| `Step.isIrregular` / `irregularCommand` / `irregularNote` | 差分ありで作業者が承認した場合のみ |
| ExecutionRecord（新テーブル） | コマンド・終了コード・時刻・端末種別・接続先・ログ内オフセット |

- 既存の `Step.result` に値がある場合は**上書きせず追記**するか確認する（手入力の結果を消さない）。
- 送信失敗時はローカルキューに残し、再接続時に再送する（§9.4）。

## 6. 記録（R4, R5）

### 6.1 状態

| 状態 | ローカルログ | 本体への送信 | 上部バー |
|---|---|---|---|
| 通常 | する | しない | なし |
| **記録中** | する | する（ステップ完了時・記録終了時） | **赤** |
| 一時停止 | する | しない（この間の実行は未割当にもならない） | **黄**「一時停止中」 |

- 「記録開始」はツールバーのボタン、または `Ctrl+Shift+R`（Mac は `Cmd+Shift+R`）。手順を開いていない場合は手順選択を促す。
- 記録は**ウィンドウ単位**（全タブが対象）。タブ単位で対象外にするチェックボックスを持つ。
- 記録開始時、本体の手順ステータスが `REVIEWED` なら `IN_PROGRESS` への変更を提案する（自動では変えない）。
- 記録中にアプリを閉じようとしたら確認する。

### 6.2 赤バー

- ウィンドウ最上部、全幅、高さ 28px 程度、赤背景（ダーク/ライト両テーマで判別できる彩度）に白文字。
- 表示内容: `● 記録中` / 手順タイトル / 経過時間 / 未送信件数 / [一時停止] [記録終了]。
- 記録中はウィンドウタイトルにも `● REC` を付け、Windows はタスクバーアイコンに赤丸のオーバーレイ、
  Mac は Dock アイコンに `REC` バッジを付ける（他ウィンドウの陰に隠れていても気付けるように）。
- 赤バーは非表示にできない。

## 7. ローカルログ（R6, R7, R8）

### 7.1 保存場所

```
<データフォルダ>/                     ← Windows: %LOCALAPPDATA%\Handrail-Terminal
                                        Mac:     ~/Library/Application Support/Handrail-Terminal
├── logs/
│   └── 2026/11/30/
│       ├── 20261130-101502_web01_3f2a.cast.gz      ← 終了済みセッション
│       └── 20261130-113010_pwsh_9c1b.cast.part     ← 記録中（未圧縮）
├── index.sqlite                                    ← ログのメタデータ（§7.4）
├── queue/                                          ← 未送信の送信データ
└── settings.json
```

- 保存先は設定で変更できる。

### 7.2 ライフサイクルと gzip 圧縮

1. タブを開いた時点で `*.cast.part`（未圧縮 asciicast）を作り、出力を追記する。1 秒ごと、
   およびマーカー書き込み時に `flush` する。
2. タブを閉じた／シェルが終了した／アプリを終了した（アップデートによる再起動を含む）ら、`.part` を gzip 圧縮して
   `*.cast.gz` を作り、検証（展開して行数一致）後に `.part` を削除する。圧縮は別スレッドで行い UI を止めない。
3. 起動時に残っている `.part`（クラッシュ・強制終了の残骸）を検出し、末尾の壊れた行を切り捨てて圧縮する。
   ログ一覧には「異常終了」と表示する。

ストリーミング圧縮（追記しながら gzip）にしない理由: 異常終了時に gzip の末尾が欠けると
標準ツールで展開しにくくなる。未圧縮で書いて終了時に圧縮するほうが復旧が単純。

### 7.3 ログ形式（asciicast v2）

```jsonl
{"version":2,"width":120,"height":32,"timestamp":1764465302,"env":{"SHELL":"bash","TERM":"xterm-256color"},
 "x-handrail":{"sessionId":"…","os":"windows","kind":"ssh","host":"web01","sshVia":"wsl:Ubuntu","procedureId":null,"appVersion":"0.1.0"}}
[0.012, "o", "web01$ "]
[3.410, "m", "{\"type\":\"step-start\",\"stepId\":\"…\",\"order\":2}"]
[3.411, "o", "sudo systemctl stop app\r\n"]
[5.020, "m", "{\"type\":\"cmd-end\",\"exit\":0}"]
[9.800, "r", "140x40"]
```

- `o` = 出力、`r` = リサイズ、`m` = マーカー（記録開始/終了、ステップ開始、コマンド境界、割当変更）。
- **`i`（入力）イベントは書かない**（§0）。
- `asciinema play` 等の既存ツールでそのまま再生できる。

### 7.4 インデックス（index.sqlite）

| 列 | 内容 |
|---|---|
| id | セッション ID（UUID） |
| path | ログファイルの相対パス |
| kind | `pwsh` / `wsl` / `zsh` / `bash` / `ssh` / `other` |
| target | 接続先（Host 名、ディストリ名） |
| startedAt / endedAt | 開始・終了時刻 |
| sizeBytes | 圧縮後サイズ |
| procedureId / procedureTitle | 記録中に開いていた手順（なければ null） |
| recorded | 記録中の区間を含むか |
| uploaded | 本体へ送信済みか（全文ログのアップロード有無） |
| abnormal | 異常終了から復旧したか |
| note | 作業者のメモ |

### 7.5 ログ一覧と削除（R8）

- 一覧（日付・接続先・手順・サイズ・記録有無・送信済み）、絞り込み、全文検索（展開して検索、ANSI 除去後）。
- 行を開くと**再生ビュー**（xterm.js で asciicast を再生、マーカー位置へジャンプ）。
- **削除**: 複数選択して削除。確認ダイアログで件数と合計サイズを表示する。
  - 記録中のセッション（`.part`）は削除できない。
  - `recorded = true` かつ `uploaded = false` のものは「本体に未送信の記録を含む」と追加で警告する。
  - 削除は**ローカルのみ**。本体にアップロード済みのログは本体側の画面で削除する（権限は本体の手順編集権限に従う）。
  - 削除したファイルは OS のごみ箱（Windows のごみ箱 / Mac のゴミ箱）に移す（`trash` クレート。mark-shell と同じ）。
- **保持期間**（設定、既定 90 日）を過ぎたものは起動時に自動削除する。ただし `recorded = true` は対象外（既定）。
- ディスク使用量の上限（既定 5GB）を超えたら古いものから警告する（自動削除はしない）。

## 8. SSH 連携（R9）

### 8.1 読み取る設定

| 環境 | 読み取り元 |
|---|---|
| Windows（PowerShell 側） | `%USERPROFILE%\.ssh\config`（`Include` を辿る） |
| Windows（WSL 側） | 各ディストリの `~/.ssh/config`。`wsl.exe -l -q` でディストリを列挙し、`wsl.exe -d <distro> -- cat ~/.ssh/config` で取得（`\\wsl$` パスは使わない。ユーザー名・ホーム解決が不要なため） |
| Mac | `~/.ssh/config`（`Include` を辿る） |

- `Host` エントリ（ワイルドカードのみの行は除く）から、`Host` / `HostName` / `User` / `Port` /
  `ProxyJump` を一覧表示用に読む。接続時の解釈は ssh 自身に任せる。
- `known_hosts` は**ハッシュ化されていないホスト名のみ**、補完候補として読む（任意）。
- 秘密鍵・`authorized_keys` は読まない。
- WSL ディストリの列挙・コマンド実行は mark-shell の `wsl.rs` を流用する。

### 8.2 ログイン先の選択

Windows:

```
新しい端末 ▼
├─ PowerShell
├─ WSL: Ubuntu-24.04
├─ WSL: Debian
├─ SSH（Windows の .ssh）
│   ├─ web01   deploy@10.0.1.11
│   └─ db01    admin@10.0.2.5 via bastion
├─ SSH（WSL: Ubuntu-24.04 の .ssh）
│   └─ stg-web  ubuntu@stg.example.internal
└─ SSH（ホストを直接入力…）
```

Mac:

```
新しい端末 ▼
├─ zsh（ログインシェル）
├─ bash
├─ SSH（~/.ssh）
│   ├─ web01   deploy@10.0.1.11
│   └─ db01    admin@10.0.2.5 via bastion
└─ SSH（ホストを直接入力…）
```

- 選択すると、Windows 側なら `ssh.exe <Host>`、WSL 側なら `wsl.exe -d <distro> -- ssh <Host>`、Mac なら
  `ssh <Host>` を PTY で起動する。鍵・エージェント・パスフレーズ入力は**それぞれの環境の ssh / ssh-agent
  （Mac はキーチェーン連携を含む）に任せる**。
- Windows で同名 Host が両方にある場合は両方を別項目として出す（どちらの鍵で入るかが違うため）。
- よく使う接続先をピン留めでき、手順ごとに「既定の接続先」をアプリ側で覚えられる（本体には保存しない）。
- `.ssh/config` はファイル監視し、変更されたら一覧を再読み込みする（WSL 側は端末メニューを開いた時に再取得）。

## 9. 本体との連携

### 9.1 認証（端末の承認とトークン）

本体の認証は HttpOnly Cookie の JWT（+ TOTP / WebAuthn）であり、デスクトップアプリから直接は使いにくい。
そこで **Handrail-Terminal 専用のトークン**を発行する。ブラウザのログイン（MFA 含む）を通った人が、
自分の PC 上のアプリを明示的に承認したときだけ発行する。

#### 9.1.1 想定する脅威

| # | 脅威 | 主な対策 |
|---|---|---|
| T1 | 承認フローのフィッシング（攻撃者が始めた承認を作業者に承認させる） | ループバック + PKCE（§9.1.2）。承認 URL だけを渡されても攻撃者はトークンを得られない |
| T2 | PC からのトークン窃取（マルウェア・バックアップ・PC の紛失） | OS の資格情報ストア、短命のアクセストークン + 使い捨てのリフレッシュトークン、再利用の検知（§9.1.3） |
| T3 | 盗まれたトークンで本体の重要操作をされる | Bearer を受け付けるのは許可リストの API だけ、権限は USER 相当が上限（§9.1.4） |
| T4 | 退職・権限変更・PC 紛失後も使われ続ける | 毎回 DB で状態を確認、絶対期限、本人・管理者による失効、パスワード変更時の一括失効（§9.1.5） |
| T5 | 偽の本体 URL への送信・通信の盗聴 | HTTPS 必須、発行元のオリジンに固定、別オリジンへのリダイレクトを追わない（§9.1.6） |
| T6 | 外部の Web ページから URL スキーム経由でアプリを操作される | `handrail-terminal://` でできることを「手順を開く」に限定（§9.1.7） |
| T7 | 社外に持ち出されたトークン（PC の外へのコピー、私物 PC への移し替え） | 本体全体の IP 制限（`ALLOWED_IPS`）に従う。制限が無効なときはトークン機能を止める（§9.1.8） |

#### 9.1.2 承認フロー（ループバック + PKCE）

デバイスコード方式（画面に表示されたコードをブラウザで入力する方式）は使わない。アプリと同じ PC の
ブラウザで承認できる環境なので、ネイティブアプリ向けの標準的な方式（OAuth 2.0 for Native Apps, RFC 8252 + PKCE, RFC 7636）
に合わせた次の流れにする。

1. アプリが乱数の `code_verifier`（32 バイト）と `state` を作り、`127.0.0.1` の空いているポートで一時的に待ち受ける。
2. 既定ブラウザで本体の `/devices/approve?code_challenge=<SHA256(verifier)>&state=<state>&redirect_port=<port>&device_name=<PC 名>&os=<windows|macos>` を開く。
3. 本体は次をすべて満たすときだけ承認画面を出す。
   - Cookie でログイン済みで、**直近 5 分以内にパスワード（MFA を設定していれば MFA も）を確認済み**。
     満たさなければ再認証を求める（Cookie が残っているだけでは承認させない）。
   - 承認画面に「PC 名・OS・アプリのバージョン・接続元 IP / 国・許可される操作（スコープ）」を表示し、
     「この PC で自分が今操作していなければ承認しないでください」と明記する。
4. 作業者が「承認」を押すと（POST、`Origin` ヘッダーの検査つき）、本体は**使い捨て・有効 60 秒の認可コード**を発行し、
   `http://127.0.0.1:<port>/callback?code=<code>&state=<state>` へリダイレクトする。リダイレクト先は `127.0.0.1` 固定で、ホストは受け付けない。
5. アプリは `state` の一致を確認し、`POST /api/devices/token` に `code` と `code_verifier` を送る。
   本体は `SHA256(code_verifier)` が手順 2 の `code_challenge` と一致する場合だけトークンを発行する。
6. アプリは待ち受けを閉じる。待ち受けは最長 5 分で自動的に閉じる。

T1 への効き方: 攻撃者が自分の PC で手順 2 の URL を作って作業者に踏ませても、手順 4 のリダイレクト先は
作業者の PC の `127.0.0.1` で、攻撃者には届かない。仮にコードを盗み見ても `code_verifier` を持たないので交換できない。

#### 9.1.3 トークンの種類と保存

| 種類 | 有効期限 | 保存場所 | 用途 |
|---|---|---|---|
| アクセストークン | **1 時間** | アプリのメモリのみ（ディスクに書かない） | API 呼び出し |
| リフレッシュトークン | アイドル **14 日** / 絶対期限 **90 日** | OS の資格情報ストア（Windows 資格情報マネージャー / macOS キーチェーン、`keyring` クレート） | アクセストークンの再発行 |

- 形式: 32 バイトの暗号学的乱数を base64url にし、接頭辞をつける（`hrt_at_…` / `hrt_rt_…`）。
  接頭辞は、誤ってリポジトリやチャットに貼られたときに機械的に検出するため（GitHub のシークレットスキャンにカスタムパターンを登録する）。
- 本体 DB には **SHA-256 のハッシュだけ**を保存する（乱数が十分に長いので、パスワード用の遅いハッシュは不要）。平文は発行時に一度返すだけ。
- **リフレッシュトークンは使い捨て（ローテーション）**。再発行のたびに新しいものに置き換え、古いものは無効にする。
  **無効になった古いリフレッシュトークンが再び使われたら、盗まれたとみなしてその端末のトークンをすべて失効**させ、
  本人の画面に通知を出す。
- 絶対期限（90 日）が来たら、ブラウザでの再承認（§9.1.2）が必要。使い続けても延長しない。
- トークンをファイル・設定・ログ・URL のクエリに書かない。本体側も `Authorization` ヘッダーをログに出さない。

将来の強化（今回はしない）: 端末ごとに鍵ペアを作ってリクエストに署名させる（DPoP, RFC 9449）と、トークンだけ盗まれても使えなくなる。
ただし鍵も同じ資格情報ストアに置くことになり、同じ PC のマルウェアには効果が薄いため、まずは上記で十分とする。

#### 9.1.4 権限の範囲

##### 方針: トークンは既存の API を一切呼べない

既存の API をトークンにも開放すると、既存 API の認可の甘さがそのままトークンに引き継がれる。
現状の本体では次のとおりで、Cookie のログイン利用者は社内の作業者に限られる前提で成り立っている。

| 既存 API | 現状の認可 | トークンに開放した場合の問題 |
|---|---|---|
| `GET /api/procedures` | ログインしていれば全手順を検索できる | 盗まれたトークンで全手順の一覧（タイトル・作成者・メモの冒頭）を抜かれる |
| `GET /api/procedures/:id` | ログインしていれば任意の手順の全項目 | 作業と関係のない手順の変数（接続先・パスワード等）まで読める |
| `PATCH /api/steps/:id/*` | **ログインしていれば任意の手順の任意のステップを更新できる**（作成者・状態の検査なし）。`executedBy` も設定されない | 完了済み・確認済みの手順の結果を書き換えられる。誰が書いたか残らない |

そこで、**トークンで呼べるのは新設する `/api/exec/*` だけ**にし、その中で作業に必要な最小限のデータと操作だけを用意する。
既存 API の認可を強化するのは別件とする（Cookie 利用者の操作も変わるため）。

- Bearer トークンは専用のミドルウェア `requireDeviceToken(scope)` でだけ受け付け、`/api/exec/*` にだけ付ける。
  既存の `requireAuth` は変更せず Cookie 専用のままにする。逆に `/api/exec/*` は Cookie を受け付けない
  （ブラウザ上の CSRF の経路を作らない）。本体画面向けの閲覧 API（実行記録タブ・ログ再生）は別のパスに Cookie 専用で作る。
- トークン発行の API（`/api/devices/*`）はトークンでは呼べない（トークンで新しいトークンを増やせないように）。

##### スコープと操作

スコープは 2 つだけにする。承認画面で「読み取りのみ」の端末も作れる（閲覧用 PC など）。

| スコープ | 操作 | 制限 |
|---|---|---|
| `exec:read` | 実行可能な手順の一覧 `GET /api/exec/procedures` | ステータスが `REVIEWED` / `IN_PROGRESS` で削除されていない手順だけ。返すのは ID・タイトル・ステータス・作業予定日・作成者名だけ（メモ・タグの全文は返さない） |
| `exec:read` | 手順の取得 `GET /api/exec/procedures/:id` | 上と同じ条件。返すのはステップ（タイトル・説明・コマンド・言語・順序・無効フラグ・戻し手順）・変数・静的チェック結果だけ。チェックリスト・添付ファイル・AI レビュー履歴は返さない。`Cache-Control: no-store` |
| `exec:write` | 作業セッションの開始 `POST /api/exec/sessions` | 手順が `IN_PROGRESS` であること。`REVIEWED` の場合は同時に `IN_PROGRESS` へ変える（**トークンで許すステータス変更はこの 1 つだけ**） |
| `exec:write` | 実行記録の登録・割当、ステップの完了・結果・イレギュラーの記録 | **自分の端末が開いている（終了していない）作業セッションの手順**のステップだけ。手順が `IN_PROGRESS` の間だけ。`executedBy` はサーバーがトークンの持ち主で設定する（クライアントの値は使わない） |
| `exec:write` | 全文ログのアップロード | 自分の端末のセッションだけ。1 セッション 50MB まで |
| （なし） | 削除・ステータスの他の変更・手順やステップの内容の編集・戻し手順の編集・AI 機能 | **トークンではできない**。ブラウザから行う |

- トークンの権限は**発行したユーザーの権限と USER ロールの共通部分**を上限とする。ADMIN が発行したトークンでも ADMIN の操作はできない。
- 作業セッションは最後の操作から 24 時間で自動的に閉じ、閉じたセッションの手順には書き込めなくなる。
  これにより、トークンが盗まれても「いま作業中の手順」以外は書き換えられない。
- ID の検査: `stepId` がセッションの `procedureId` に属するか、`recordId` / `sessionId` が自分の端末のものかを毎回検査する。
  見つからない場合と権限がない場合は区別せず 404 を返す（存在の有無を漏らさない）。
- 誰がどの手順を実行してよいか（担当者の割り当て）は本体に概念がないため、現状どおり「ログインできる作業者なら誰でも」とする。
  担当者で絞る場合は本体側に実行担当者の項目を追加する（未決事項）。

#### 9.1.5 失効と監視

- リクエストのたびに DB を引き、次のどれかに当てはまれば拒否する: 失効済み / 期限切れ / ユーザーが削除・無効化された。
  （既存の Cookie の JWT は署名だけで判定しているが、トークンは毎回状態を確認する。）
- 本人は本体の設定画面で、自分の端末の一覧（PC 名・OS・発行日時・最終使用日時・最終接続元 IP / 国）を見て失効できる。
- ADMIN はユーザー単位で全端末を失効できる。
- **パスワード変更・MFA のリセット・ロール変更・ユーザー削除のときは、そのユーザーのトークンを自動ですべて失効**する。
- 発行・失効・リフレッシュトークンの再利用検知・認証失敗を監査ログに残す。
- 承認画面とトークン交換 API にはレート制限をかける（同一 IP・同一ユーザーごと）。認可コードは 1 回使ったら無効。
- 1 ユーザーあたりの有効な端末数に上限を設ける（既定 5）。

#### 9.1.6 通信先の固定

- 本体 URL は `https://` のみ受け付ける（開発用に `http://localhost` / `127.0.0.1` だけ例外）。
- トークンは発行を受けたオリジンに紐づけて保存し、そのオリジン以外には送らない。本体 URL を変えたらトークンを破棄して再承認させる。
- HTTP クライアントは自動リダイレクトを無効にする（別オリジンへ `Authorization` が送られるのを防ぐ）。

#### 9.1.7 URL スキームの制限

`handrail-terminal://` は任意の Web ページから起動できるため、次を守る。

- できるのは**手順を開いて表示することだけ**。コマンドの送信・実行、記録の開始、本体 URL の変更、承認フローの完了には使えない。
- 開く手順の ID はアプリが自分のトークンで本体から取得し直す（URL に含まれるタイトル等は表示に使わない）。

#### 9.1.8 接続元 IP の制限

**本体全体の IP 制限（`ALLOWED_IPS`）にそのまま従う。トークン専用の許可リストは作らない。**

- 本体には全体の IP 制限がある（`src/worker/ip-allowlist.ts`、`wrangler.toml` の `ALLOWED_IPS`）。
  Worker の入口（`src/worker/index.ts`）で認証より前に評価され、画面・API のすべてが対象になる。
  したがって承認（`POST /api/devices/approve`）・トークン交換（`POST /api/devices/token`）・`/api/exec/*` も、
  **許可されていない IP からはトークンの検証より前に 403 になる**。追加の実装は要らない。
- 判定に使う接続元 IP は `CF-Connecting-IP`（Cloudflare が設定し、クライアントは偽装できない）。既存実装のまま。
- **安全側の補強を 1 点だけ入れる**: `ALLOWED_IPS` が空・未設定（＝全体の制限なし）のときは、
  トークンの発行と `/api/exec/*` を拒否する（ローカル開発の `localhost` は除く）。
  全体の制限を外したときに、トークンだけが社外から使える状態になるのを防ぐため。
  社外からの利用を認める場合は、この補強を外す判断を明示的に行う。
- 承認時と最終利用時の接続元 IP / 国を記録し、承認画面と端末一覧に表示する（§9.1.5）。

##### アプリ側の振る舞い

- 403 を受けたら「この場所からは作業記録を送れません（社内ネットワークまたは VPN に接続してください）」と表示し、
  送信キュー（§9.4）に溜めて作業は続けられるようにする。ローカル記録は止めない。
- 許可された場所に戻ったら自動で再送する。

##### IP 制限の限界

- 許可された拠点・VPN の中の別の PC からは通る。IP 制限は「社外に持ち出されたトークン」を止めるもので、
  社内での不正利用はトークンの失効・監査ログ（§9.1.5）で対処する。
- 範囲外からの利用は入口で拒否されるため、アプリ側ではどの端末のトークンだったかを記録しない（入口での拒否は既存どおり）。

#### 9.1.9 対策の限界

- PC がマルウェアに乗っ取られている場合、資格情報ストアの中身も画面操作も奪えるため、トークンの窃取は防げない。
  その場合でも、§9.1.4 によって被害は「手順の閲覧と実行記録の書き込み」に限られ、§9.1.5 で即時に止められる。
- ローカルの実行ログ（§7）はトークンとは別に、PC 上に平文で残る。PC 自体のディスク暗号化（BitLocker / FileVault）を利用条件とする。

### 9.2 本体に追加する API（案）

**端末の承認・管理（`ALLOWED_IPS` の制限つき、§9.1.8）**

| メソッド・パス | 用途 |
|---|---|
| `GET /devices/approve`（画面）/ `POST /api/devices/approve` | 承認画面と承認（Cookie + 直近の再認証が必要、§9.1.2） |
| `POST /api/devices/token` | 認可コード + `code_verifier` の交換、リフレッシュトークンによる再発行（Cookie もトークンも不要、レート制限あり） |
| `GET /api/devices` / `DELETE /api/devices/:id` | 端末の一覧・失効（ブラウザから。Cookie のみ） |
| `DELETE /api/users/:id/devices` | ユーザーの全端末の失効（ADMIN、Cookie のみ） |

**トークン用（`/api/exec/*`、Bearer のみ、§9.1.4 / §9.1.8 の制限つき）**

| メソッド・パス | スコープ | 用途 |
|---|---|---|
| `GET /api/exec/procedures` | `exec:read` | 実行可能な手順の一覧（最小限の項目） |
| `GET /api/exec/procedures/:id` | `exec:read` | 作業に必要な項目だけの手順・変数・静的チェック結果 |
| `POST /api/exec/sessions` | `exec:write` | ExecutionSession を作成（procedureId, kind, target, startedAt）。`REVIEWED` なら `IN_PROGRESS` へ |
| `PATCH /api/exec/sessions/:id` | `exec:write` | 終了時刻・状態の更新 |
| `POST /api/exec/sessions/:id/records` | `exec:write` | ExecutionRecord の登録（複数件まとめて可、冪等キー付き） |
| `PATCH /api/exec/records/:id` | `exec:write` | 割当先 Step の変更 |
| `PATCH /api/exec/sessions/:id/steps/:stepId` | `exec:write` | ステップの完了・結果・イレギュラーの記録（既存のステップ API は使わない） |
| `PUT /api/exec/sessions/:id/log` | `exec:write` | 全文ログ（`.cast.gz`、マスキング後）を R2 にアップロード（50MB まで） |
| `GET /api/exec/client-version` | （認証不要） | 本体が受け付ける Handrail-Terminal の最低バージョン（§12.4） |

**本体画面用（Cookie のみ）**

| メソッド・パス | 用途 |
|---|---|
| `GET /api/procedures/:id/executions` | 手順の実行記録（実行記録タブ） |
| `GET /api/executions/:sessionId/log` | 全文ログの取得（再生用） |
| `DELETE /api/executions/:sessionId` | 本体側の削除（手順の作成者または ADMIN） |

### 9.3 本体に追加するテーブル（案）

```
Device                       -- 承認された端末 1 台 = 1 行
  id, userId(FK cascade), name, os, clientVersion, scopes('exec:read'|'exec:read exec:write'),
  approvedIp, createdAt, lastUsedAt, lastIp, lastCountry,
  absoluteExpiresAt, revokedAt, revokedReason

DeviceSecurityEvent          -- リフレッシュトークンの再利用検知、失効など
  id, deviceId(null 可), userId(null 可), type, ip, country, path, createdAt

DeviceToken                  -- アクセストークン・リフレッシュトークン（ハッシュのみ）
  id, deviceId(FK cascade), kind('ACCESS'|'REFRESH'), tokenHash(unique),
  expiresAt, usedAt(REFRESH の使用済み判定), replacedBy, createdAt

DeviceAuthCode               -- 認可コード（60 秒・使い捨て）
  codeHash(PK), userId, codeChallenge, deviceName, os, expiresAt, usedAt

ExecutionSession
  id, procedureId(FK, set null), userId(username 文字列), kind, target, os,
  startedAt, endedAt, logFileId(FK File, null 可), clientVersion, createdAt

ExecutionRecord
  id, sessionId(FK cascade), stepId(FK Step, set null, null=手順外),
  command, output(上限 64KB), outputTruncated, exitCode(null 可),
  startedAt, endedAt, source('BUTTON'|'TYPED'), logOffset, idempotencyKey(unique)
```

- 既存の流儀に合わせ、実行者は FK ではなく username 文字列（`executedBy` と同じ）。
- 全文ログは既存の `File` / R2（`/api/files/object/<key>`）を使う。
- 本体の作業画面に「実行記録」タブを追加し、ステップごとに ExecutionRecord と再生リンクを表示する。
- 本体の作業画面に Handrail-Terminal のダウンロード案内（GitHub Releases の最新版へのリンク）を置く。

### 9.4 送信とオフライン

- 送信データは先に `queue/` に JSON として書き、成功したら消す（at-least-once、`idempotencyKey` で重複排除）。
- 本体に接続できない間も作業は続けられる。赤バーに未送信件数を表示する。

### 9.5 マスキング（送信前）

- 本体の変数のうち**秘密扱いのもの**（変数名が `*PASSWORD*` / `*SECRET*` / `*TOKEN*` 等、または
  本体側で秘密フラグを持たせる）の値を、送信する出力・コマンド・全文ログ中で `***` に置換する。
- 追加のマスキング規則（正規表現）を設定できる。既定で AWS キー、`-----BEGIN … PRIVATE KEY-----` ブロック等を含める。
- ローカルログはマスキングしない（本人の端末内の証跡のため）。この点は設定画面に明記する。

## 10. 設定項目

| 項目 | 既定 |
|---|---|
| 本体 URL | （初回起動時に入力） |
| ログ保存先 / 保持期間 / 容量警告 | §7.1 / 90 日 / 5GB |
| 既定シェル | Windows: PowerShell 7（なければ Windows PowerShell 5.1）／ Mac: ログインシェル |
| シェル統合の注入（ローカル / リモート） | オン / オフ |
| プロンプト検出の正規表現（フォールバック用） | `[$#>%]\s*$` |
| 危険コマンドの確認 | オン |
| マスキング規則 | §9.5 |
| アップデートの自動確認 | オン（起動時に 1 日 1 回） |
| 文字の大きさ・配色・スクロールバック行数 | 14 / ダーク（OS に追従・ライト・Campbell・PowerShell・Solarized・One Dark・Dracula・Nord・Monokai から選べる。アプリ全体と端末に当たり、変えるとすぐ反映。ライト・ダーク以外のアプリの色は端末の色から作り、文字が読める濃さ（4.5:1 以上）にそろえる） / 10,000 行 |

## 11. 実装構成

### 11.1 リポジトリ構成

mark-shell と同じ構成にする。

```
handrail-terminal/
├── .github/workflows/
│   ├── ci.yml                # PR・main への push でテスト（§12.2）
│   └── release.yml           # v* タグでビルド・公開（§12.2）
├── crates/
│   └── core/                 # OS・Tauri に依存しない処理（単体テストの中心）
│       └── src/
│           ├── asciicast.rs  # 書き込み・読み込み・壊れた末尾の修復
│           ├── segment.rs    # OSC 133 / フォールバック区切り → ExecutionRecord
│           ├── ssh_config.rs # Host / Include のみの軽量パーサ
│           ├── mask.rs       # マスキング
│           └── vars.rs       # 変数展開（本体と同じ規則）
├── src-tauri/
│   ├── src/
│   │   ├── main.rs / lib.rs
│   │   ├── pty.rs            # portable-pty ラッパ（mark-shell から流用）
│   │   ├── shells.rs         # シェル列挙・シェル統合スクリプトの注入（mark-shell から流用・拡張）
│   │   ├── wsl.rs            # WSL ディストリ列挙（Windows のみ、mark-shell から流用）
│   │   ├── log_store.rs      # .part → .gz、復旧、index.sqlite、ごみ箱への削除
│   │   ├── api.rs            # 本体 API クライアント、デバイス認証、送信キュー
│   │   ├── badge.rs          # タスクバーのオーバーレイ / Dock バッジ
│   │   └── commands.rs       # Tauri invoke ハンドラ
│   ├── capabilities/default.json
│   ├── icons/
│   ├── windows/hooks.nsh     # アンインストール時に URL スキーム登録を消す
│   └── tauri.conf.json
├── src/                      # WebView 側（Svelte 5 + xterm.js）
├── docs/                     # 本仕様書は新リポジトリ作成時にここへ移す
└── README.md                 # 開発手順・リリース手順
```

### 11.2 主なクレート・パッケージ

| 用途 | 名前 |
|---|---|
| GUI | `tauri` v2、`tauri-plugin-dialog` / `-opener` / `-window-state` / `-deep-link` |
| 自動アップデート | `tauri-plugin-updater`、`tauri-plugin-process`（再起動） |
| PTY | `portable-pty` 0.9 |
| gzip | `flate2` |
| ローカル DB | `rusqlite`（bundled） |
| HTTP | `reqwest`（rustls） |
| 資格情報 | `keyring` |
| ファイル監視 | `notify` |
| ごみ箱 | `trash` |
| パス | `dirs` |
| 非同期 | `tokio` |
| 端末表示（WebView） | `@xterm/xterm` 6、`@xterm/addon-fit` / `-unicode11` / `-web-links` |

## 12. ビルド・配布・自動アップデート（R11〜R14）

mark-shell（`junmt/mark-shell` の `.github/workflows/release.yml`、`src-tauri/tauri.conf.json`）と同じ方式にする。

### 12.1 リポジトリを本体と分ける理由

- 本体リポジトリ（`thinkingreed-inc/sagyorireki`）は **private**。private リポジトリの Releases は
  認証なしでダウンロードできず、**アプリの自動アップデートが `latest.json` を取得できない**。
- 本体のタグ・リリースと混ざらない（`releases/latest` が常に Handrail-Terminal の最新を指す必要がある）。
- アプリ自体には秘密情報を含めない（本体 URL もトークンも利用者が入力・取得する）ため、公開リポジトリで問題ない。

### 12.2 GitHub Actions

**`ci.yml`**（PR と main への push）

| ジョブ | ランナー | 内容 |
|---|---|---|
| test | `windows-latest`, `macos-latest`（matrix） | `npm ci` → `npm run check` → `npm test` → `cargo fmt --check` → `cargo clippy -D warnings` → `cargo test`（`crates/core`, `src-tauri`） |

**`release.yml`**（`v1.2.3` 形式のタグを push）

| ジョブ | ランナー | 内容 |
|---|---|---|
| prepare | `ubuntu-latest` | タグ形式を検証し、GitHub Release を作成（本文に OS 別のダウンロード案内） |
| windows | `windows-latest` | タグからバージョンを `tauri.conf.json` に設定 → テスト → `tauri-apps/tauri-action` で `-setup.exe` / `.msi` と更新用ファイルをビルド・添付 → 単体実行版 `-portable.exe` を添付 |
| macos | `macos-latest` | Rust ターゲット `aarch64-apple-darwin,x86_64-apple-darwin` → テスト → `tauri-action`（`--target universal-apple-darwin`）で `_universal.dmg` と更新用ファイルをビルド・添付 |

- アプリのバージョンは**タグから取る**（`tauri.conf.json` の値はビルド時に上書き）。
- `swatinem/rust-cache` でビルドを短縮する。
- `latest.json` は `tauri-action` が Windows・Mac 両方の更新ファイルの情報をまとめて Release に添付する。

必要な GitHub Secrets:

| 名前 | 内容 |
|---|---|
| `TAURI_SIGNING_PRIVATE_KEY` | 更新ファイルの署名鍵（`npx tauri signer generate` で作成。パスワードなし）。公開鍵は `tauri.conf.json` の `plugins.updater.pubkey` に書く |
| `GITHUB_TOKEN` | 自動で与えられるもの（`permissions: contents: write`） |

署名鍵は mark-shell と**別の鍵**を作る（片方の漏えいがもう片方に波及しないように）。

### 12.3 セットアップファイル

| OS | ファイル | 用途 |
|---|---|---|
| Windows | `Handrail-Terminal_<ver>_x64-setup.exe` | 通常のインストーラー（NSIS、ユーザー単位インストール、管理者権限不要） |
| Windows | `Handrail-Terminal_<ver>_x64_ja-JP.msi` | 管理者が配布するとき |
| Windows | `Handrail-Terminal_<ver>_x64-portable.exe` | インストールせずに使う単体 exe（WebView2 ランタイムが必要。自動アップデート不可） |
| Mac | `Handrail-Terminal_<ver>_universal.dmg` | Apple Silicon / Intel 両対応。`Handrail-Terminal.app` を `Applications` に入れる |

- Windows: WebView2 ランタイムが無ければインストーラーが取得する（`webviewInstallMode: downloadBootstrapper`）。
  `handrail-terminal://` の URL スキームをインストーラーが登録し、アンインストール時に消す（`hooks.nsh`）。
- Mac: mark-shell と同じく**アドホック署名**（`APPLE_SIGNING_IDENTITY: '-'`）。公証（notarization）はしないため、
  初回起動時に警告が出る。右クリック →「開く」または「システム設定」→「プライバシーとセキュリティ」から許可する旨を
  Release 本文と README に書く。
- Windows のコード署名も当面はしない（SmartScreen の警告が出る。「詳細情報」→「実行」）。社外配布が必要になったら
  Windows のコード署名証明書・Apple Developer ID による署名と公証を追加する（未決事項）。

### 12.4 自動アップデート

`tauri.conf.json`:

```json
"plugins": {
  "updater": {
    "pubkey": "<署名鍵の公開鍵>",
    "endpoints": ["https://github.com/<owner>/handrail-terminal/releases/latest/download/latest.json"],
    "windows": { "installMode": "passive" }
  }
},
"bundle": {
  "createUpdaterArtifacts": true,
  "targets": ["nsis", "msi", "dmg", "app"]
}
```

動作:

- 起動時に 1 日 1 回、自動で確認する（設定で無効化可）。設定画面・メニューから手動でも確認できる。
- 新しい版があればトーストで知らせ、作業者の承認でダウンロード → 署名検証 → インストール → 再起動する。
  勝手にインストールはしない。
- **記録中・端末が開いている間は更新を適用しない**。インストールは「記録を終了し、すべての端末を閉じた後」か
  「次回起動時」を選ばせる。再起動前には全セッションのログを確定（gzip 化）させる（§7.2）。
  作業中に端末が消えると作業事故につながるため、ここは mark-shell より厳しくする。
- 単体実行版（portable）は自身を置き換えられないので、新版があれば Release ページを開くよう案内する
  （mark-shell と同じ）。
- オフライン・確認失敗時は何もしない（手動確認のときだけエラーを表示）。
- 本体 API が古いクライアントを受け付けなくなった場合（`GET /api/exec/client-version` の最低バージョン未満）は、
  本体への送信を止めて更新を促す。ローカル記録は続ける。

### 12.5 リリース手順（README に記載する内容）

1. `main` で CI が通っていることを確認する。
2. `git tag v0.2.0 && git push origin v0.2.0`
3. Actions の `release` が完了すると Release にインストーラーと `latest.json` が揃い、
   インストール済みのアプリが次回確認時に更新を検知する。

## 13. セキュリティ・運用上の注意

- キー入力を記録しないため、`read -s` 等で入力したパスワードは残らない。**ただし画面に表示されたもの
  （`cat .env` の出力など）はローカルログに残る**。送信時はマスキングするが、完全ではないことを画面で周知する。
- 「▶実行」は誤送信が最も危険な操作。送り先タブの取り違えを防ぐため、送り先を常に手順パネルに表示し、§4.2 の確認を行う。
- AI 除外タグ（`AI除外`）の手順の実行記録は、本体の AI 機能に渡さない（既存方針の踏襲）。
- トークンの脅威と対策は §9.1 にまとめた。漏えい時は本体画面から即時失効でき、再利用が検知されれば自動で失効する。
- アップデートは署名検証に通ったものだけを適用する。署名鍵は GitHub Secrets と管理者の手元（バックアップ）にのみ置く。
- アプリが通信するのは「本体」と「更新確認（GitHub）」のみ。テレメトリは送らない。

## 14. 段階的な実装計画

| フェーズ | 内容 | 要件 |
|---|---|---|
| **P0: 土台** | 公開リポジトリ作成、mark-shell から PTY・シェル列挙・WSL・updater を移植、`ci.yml` / `release.yml`、署名鍵、v0.1.0 で Windows / Mac のインストーラーと自動アップデートが動くことを確認 | R10〜R14 |
| **P1: 記録する端末** | 常時ローカル記録、gzip、異常終了復旧、ログ一覧・削除・再生 | R6, R7, R8 |
| **P2: SSH 連携** | Windows / WSL / Mac の `.ssh/config` 読み取り、接続先メニュー、ピン留め | R9 |
| **P3: 手順表示と実行** | デバイス認証、手順パネル、▶実行・貼付のみ、変数展開、危険コマンド確認、記録ボタン・赤バー・バッジ | R2, R3, R4, R5 |
| **P4: 対応付けと送信** | Segmenter（OSC 133 + フォールバック）、割当 UI、本体 API・テーブル追加、完了時の結果送信、マスキング、送信キュー、本体の「実行記録」表示 | R1 |
| P5（任意） | リモートへのシェル統合注入、全文ログの本体アップロードと本体内再生、カスタム URL スキーム | — |

P0〜P2 は本体に手を入れずに単体で使える。配布の仕組みを最初に作ることで、以降は機能ごとに配布して試せる。

## 15. 未決事項

1. ~~公開リポジトリのオーナー~~ → `thinkingreed-inc/handrail-terminal` に決定。
2. Windows コード署名・Apple Developer ID による署名と公証を行うか（社外の作業者に配る場合は事実上必要）。
3. 手順なしで端末だけ使った作業も、本体に「手順外の作業記録」として送れるようにするか。
4. 全文ログの本体アップロードを既定でオンにするか（R2 容量・情報管理の観点）。
5. 秘密変数の判定を変数名の規則で行うか、本体の変数に秘密フラグを追加するか。
6. 複数人が同じ手順を別端末で同時に記録した場合の扱い（ステップ単位のロックを入れるか）。
7. 手順ごとに実行担当者を割り当て、トークンで書き込めるのを担当者に限定するか（本体に項目追加が必要）。
8. 既存のステップ API（`PATCH /api/steps/:id/*`）に作成者・状態の検査と `executedBy` の記録を加えるか（トークンとは別件。Cookie 利用者の操作にも影響する）。
