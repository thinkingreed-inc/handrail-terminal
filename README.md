# Handrail-Terminal

手順書（作業履歴アプリ「Handrail」）を見ながら同じウィンドウで作業し、実際に実行したコマンドと出力を手順の各ステップと対にして記録する端末アプリです。Windows と macOS に対応しています。仕様は [docs/spec.md](docs/spec.md)、本体との API 契約は [docs/api-contract.md](docs/api-contract.md) にあります。

- 左に手順書、右に端末（PowerShell・WSL・SSH）。ステップの「▶ 実行」で、変数を展開したコマンドを端末に送ります
- 「● 記録開始」で、区切ったコマンドと出力を本体のステップに送ります。記録中は上部に赤いバーが出ます
- 記録していなくても、端末の内容は常にローカルに残ります（asciicast 形式、端末ごとに gzip）。ログ一覧から再生・検索・削除できます
- Windows と各 WSL ディストリの `~/.ssh/config`（Mac は `~/.ssh/config`）からログイン先を選べます
- 本体への承認はブラウザで行います（ループバック + PKCE）。トークンは OS の資格情報ストアに保存します

## 必要なもの

- **Windows 10 / 11** または **macOS 11 以降**（Apple Silicon / Intel）
- [Node.js](https://nodejs.org/) 20 以降
- [Rust](https://www.rust-lang.org/)（stable、`rustup` で）
- **Windows**: Visual Studio の「C++ によるデスクトップ開発」（MSVC と Windows SDK）、WebView2 ランタイム（Windows 11 は標準で入っている）
- **macOS**: Xcode Command Line Tools（`xcode-select --install`）

Google ドライブなどの同期フォルダではなく、ローカルのディスクに置いてください（同期フォルダでは `npm install` が失敗します）。

## 開発

```sh
npm install
npm run tauri dev          # 開発モードで起動（画面の変更はすぐ反映される）
```

本体をローカルで動かしている場合は、設定の「本体の URL」に `http://localhost:<ポート>` を入れて承認してください（本体の `ALLOWED_IPS` が空でも localhost だけは連携できます）。

## テスト

```sh
npm test                     # 画面（変数展開、コマンドの割り当て、URL スキーム、ログの読み込み）
npm run check                # 型チェック
cd crates/core && cargo test # 共通部品（asciicast、コマンドの区切り、ssh_config、マスキング、ANSI 除去）
cd src-tauri && cargo test   # アプリ（ログの保存・復旧・削除、送信キュー、承認の受け取り、シェル統合）
```

## 配布用のビルド

```sh
npm run tauri build        # src-tauri/target/release/bundle/ にインストーラーを作る（Windows は .msi / -setup.exe、Mac は .dmg / .app）
```

`v1.2.3` 形式のタグを GitHub に push すると、GitHub Actions（`.github/workflows/release.yml`）がテストし、Windows 用（`-setup.exe`・`.msi`・`-portable.exe`）と Mac 用（`_universal.dmg`）のインストーラーを作って Releases に公開します。アプリのバージョンはタグから取ります。署名した更新ファイルと `latest.json` も添付され、インストール済みのアプリはこれを使って自動で更新します（記録中・端末を開いている間は更新しません）。

```sh
git tag v0.2.0
git push origin v0.2.0
```

リポジトリの Secrets に、更新ファイルの署名鍵 `TAURI_SIGNING_PRIVATE_KEY`（`npx tauri signer generate` で作ったもの。パスワードなし）を登録しておく必要があります。公開鍵は `src-tauri/tauri.conf.json` の `plugins.updater.pubkey` にあります。署名鍵をなくすと、インストール済みのアプリを自動更新できなくなるので、必ずバックアップしてください。

## 構成

| パス | 内容 |
| --- | --- |
| `src/` | 画面（Svelte 5 + TypeScript） |
| `src/lib/store.svelte.ts` | 画面の状態（端末、手順、記録、割り当て、完了、アップデート） |
| `src/lib/procedure.ts` | 変数展開・コマンドの比較・割り当て・URL スキームの解釈 |
| `crates/core/` | OS に依存しない処理（asciicast、コマンドの区切り、ssh_config、マスキング、ANSI 除去） |
| `src-tauri/src/pty.rs` | 疑似端末。出力を画面へ送り、ログに書き、コマンドを区切る |
| `src-tauri/src/integration.rs` | シェル統合（bash / zsh / PowerShell に OSC 133 を出させる） |
| `src-tauri/src/log_store.rs` | ローカルログ（gzip 化・異常終了からの復旧・一覧・検索・削除） |
| `src-tauri/src/ssh.rs` | `.ssh/config` の読み取り（Windows・WSL・Mac） |
| `src-tauri/src/api.rs` | 本体との通信と承認（ループバック + PKCE、資格情報ストア） |
| `src-tauri/src/queue.rs` | 本体への送信キュー（オフライン時は溜めて再送、マスキング） |
