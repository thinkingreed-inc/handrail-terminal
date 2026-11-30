# Handrail-Terminal ⇔ 本体 API 契約

[handrail-terminal.md](spec.md) §9 の API の、リクエスト・レスポンスの正確な形。
本体（このリポジトリ）と Handrail-Terminal（`thinkingreed-inc/handrail-terminal`）の両方がこれに従う。

- すべて JSON（UTF-8）。日時は ISO 8601（UTC、`2026-11-30T01:23:45.678Z`）。
- エラーは `{ "error": "<人が読む日本語>", "code": "<機械向けの識別子>" }`。
- すべてのリクエストは本体全体の IP 制限（`ALLOWED_IPS`）を受ける。範囲外は入口で `403 Forbidden`（本文はテキスト）。
- 契約のバージョンを変えるときは `GET /api/exec/client-version` の `apiVersion` を上げる。

## 1. 端末の承認（ループバック + PKCE）

### 1.1 承認画面 `GET /devices/approve`（SPA のページ）

クエリ:

| 名前 | 内容 |
|---|---|
| `code_challenge` | `BASE64URL(SHA256(code_verifier))`、43 文字 |
| `code_challenge_method` | `S256` 固定 |
| `state` | アプリが作った乱数（16〜128 文字の `[A-Za-z0-9_-]`） |
| `redirect_port` | アプリが `127.0.0.1` で待ち受けているポート（1024〜65535） |
| `device_name` | PC 名（1〜100 文字） |
| `os` | `windows` / `macos` / `linux` |
| `app_version` | `0.1.0` 形式 |

未ログインならサインイン画面を経て戻ってくる。画面ではパスワード（TOTP を設定していれば TOTP コードも）を再入力させ、
権限（`読み取りのみ` / `読み取りと記録`）を選ばせる。

### 1.2 `POST /api/devices/approve`（Cookie 必須）

`Origin` が本体と同一でなければ 403。

```json
{
  "password": "…",
  "totpCode": "123456",
  "codeChallenge": "…43 文字…",
  "state": "…",
  "redirectPort": 51234,
  "deviceName": "JUN-PC",
  "os": "windows",
  "appVersion": "0.1.0",
  "scope": "write"
}
```

- `totpCode` は TOTP 有効ユーザーのみ必須。バックアップコードも受け付ける。
- `scope`: `read` → `exec:read`、`write` → `exec:read exec:write`。

成功 `200`:

```json
{ "redirectUrl": "http://127.0.0.1:51234/callback?code=<認可コード>&state=<state>" }
```

SPA は `location.href = redirectUrl` で遷移する。

| 状態 | 応答 |
|---|---|
| パスワード / TOTP 不一致 | `401 { code: "reauth_failed" }` |
| 有効な端末数が上限（5） | `409 { code: "device_limit" }` |
| `ALLOWED_IPS` が空（本番・プレビュー） | `403 { code: "device_tokens_disabled" }` |
| レート制限 | `429 { code: "rate_limited" }` |

認可コードは 32 バイト乱数の base64url、有効 60 秒、1 回限り。

### 1.3 `POST /api/devices/token`（認証不要）

認可コードの交換:

```json
{ "grantType": "authorization_code", "code": "…", "codeVerifier": "…43〜128 文字…" }
```

リフレッシュ:

```json
{ "grantType": "refresh_token", "refreshToken": "hrt_rt_…" }
```

成功 `200`（両方共通）:

```json
{
  "accessToken": "hrt_at_…",
  "accessTokenExpiresAt": "2026-11-30T02:23:45.678Z",
  "refreshToken": "hrt_rt_…",
  "refreshTokenExpiresAt": "2026-12-14T01:23:45.678Z",
  "device": { "id": "…", "name": "JUN-PC", "scopes": ["exec:read", "exec:write"] },
  "user": { "username": "user1", "name": "利用者1" }
}
```

- `refreshTokenExpiresAt` はアイドル期限（14 日）と絶対期限（承認から 90 日）の早いほう。
- リフレッシュのたびに新しいリフレッシュトークンを返す。古いものは無効になる。

| 状態 | 応答 |
|---|---|
| コード不正・期限切れ・使用済み、verifier 不一致 | `400 { code: "invalid_grant" }` |
| リフレッシュトークン不正・期限切れ・端末失効 | `401 { code: "invalid_grant" }` |
| **使用済みのリフレッシュトークンの再利用** | `401 { code: "token_reused" }`。サーバーはその端末を失効させる |
| `ALLOWED_IPS` が空 | `403 { code: "device_tokens_disabled" }` |
| レート制限 | `429 { code: "rate_limited" }` |

### 1.4 端末の管理（Cookie のみ）

| メソッド・パス | 内容 |
|---|---|
| `GET /api/devices` | 自分の端末一覧 `{ "devices": Device[] }`（失効済みも 30 日分含む） |
| `DELETE /api/devices/:id` | 自分の端末を失効 `{ "ok": true }` |
| `GET /api/users/:id/devices` | （ADMIN）指定ユーザーの端末一覧 |
| `DELETE /api/users/:id/devices` | （ADMIN）指定ユーザーの全端末を失効 `{ "revoked": 2 }` |

```ts
type Device = {
  id: string; name: string; os: string; clientVersion: string; scopes: string[];
  approvedIp: string | null; createdAt: string; lastUsedAt: string | null;
  lastIp: string | null; lastCountry: string | null; absoluteExpiresAt: string;
  revokedAt: string | null; revokedReason: string | null;
};
```

`revokedReason`: `user` / `admin` / `token_reused` / `password_changed` / `mfa_reset` / `role_changed` / `user_deleted`。

## 2. 作業用 API `/api/exec/*`（Bearer のみ）

`Authorization: Bearer hrt_at_…`。Cookie は無視する。

共通のエラー:

| 状態 | 応答 |
|---|---|
| トークンなし・不正・期限切れ・端末失効 | `401 { code: "unauthorized" }`（アプリはリフレッシュを試み、だめなら再承認） |
| スコープ不足 | `403 { code: "insufficient_scope" }` |
| 対象が存在しない・権限がない（区別しない） | `404 { code: "not_found" }` |
| 手順の状態が条件を満たさない | `409 { code: "invalid_state" }` |
| `ALLOWED_IPS` が空 | `403 { code: "device_tokens_disabled" }` |

### 2.1 `GET /api/exec/client-version`（認証不要）

```json
{ "apiVersion": 1, "minClientVersion": "0.1.0" }
```

### 2.2 `GET /api/exec/me`（`exec:read`）

```json
{ "user": { "username": "user1", "name": "利用者1" }, "device": { "id": "…", "name": "JUN-PC", "scopes": ["exec:read","exec:write"] } }
```

### 2.3 `GET /api/exec/procedures?q=<検索語>`（`exec:read`）

`REVIEWED` / `IN_PROGRESS`、未削除の手順。最終更新の新しい順に最大 100 件。`q` はタイトルの部分一致。

```json
{
  "procedures": [
    { "id": "…", "title": "web01 リリース", "status": "IN_PROGRESS",
      "executionDate": "2026-11-30T00:00:00.000Z", "authorName": "admin", "updatedAt": "…" }
  ]
}
```

### 2.4 `GET /api/exec/procedures/:id`（`exec:read`）

条件は 2.3 と同じ。`Cache-Control: no-store`。

```json
{
  "id": "…", "title": "…", "status": "IN_PROGRESS",
  "executionDate": "2026-11-30T00:00:00.000Z",
  "variables": { "HOST": "web01" },
  "steps": [
    { "id": "…", "order": 1, "title": "…", "description": "…", "command": "sudo systemctl stop app",
      "language": "shell", "isDisabled": false, "isCompleted": false, "isIrregular": false,
      "result": null, "executedBy": null, "executedAt": null,
      "rollbackDescription": null, "rollbackCommand": null, "rollbackLanguage": "shell" }
  ],
  "lint": [ { "ruleId": "…", "severity": "CRITICAL", "category": "DESTRUCTIVE", "stepId": "…",
              "stepOrder": 2, "title": "…", "detail": "…", "suggestion": "…" } ]
}
```

- 変数展開はクライアントで行う。規則は本体の `src/lib/variables.ts` と同じ:
  `{{ 名前 }}`（前後空白は無視）を置換、システム変数 `YYYYMMDD` は `executionDate`（なければ今日）の**ローカル日付**、
  カスタム変数が優先、未定義はそのまま残す。
- `lint` は静的チェック（`src/lib/procedureLint.ts`）の結果。AI は使わない。

### 2.5 `POST /api/exec/sessions`（`exec:write`）

```json
{ "clientSessionId": "<アプリ側の UUID>", "procedureId": "…", "kind": "ssh", "target": "web01",
  "os": "windows", "startedAt": "…" }
```

- 手順は `REVIEWED` または `IN_PROGRESS`。`REVIEWED` なら `IN_PROGRESS` に変える。
- `clientSessionId` が同じ端末で既にあれば、それを返す（冪等）。

`201`（冪等で既存なら `200`）:

```json
{ "session": { "id": "…", "clientSessionId": "…", "procedureId": "…", "startedAt": "…", "endedAt": null },
  "procedureStatus": "IN_PROGRESS" }
```

### 2.6 `PATCH /api/exec/sessions/:id`（`exec:write`）

```json
{ "endedAt": "…" }
```

自分の端末のセッションのみ。`{ "session": … }` を返す。終了済みのセッションには以降書き込めない（`409 invalid_state`）。
最後の操作から 24 時間たったセッションも終了扱い。

### 2.7 `POST /api/exec/sessions/:id/records`（`exec:write`）

```json
{
  "records": [
    { "idempotencyKey": "<UUID>", "stepId": "…或いは null", "command": "sudo systemctl stop app",
      "output": "…", "outputTruncated": false, "exitCode": 0,
      "startedAt": "…", "endedAt": "…", "source": "BUTTON", "logOffset": 12.345 }
  ]
}
```

- 1 回 100 件まで。`output` は 64KB（UTF-8 バイト）まで、超えたら 400。
- `stepId` はセッションの手順に属するもの。手順が `IN_PROGRESS` のときだけ。
- 同じ `idempotencyKey` は登録済みのものを返す。

`200`: `{ "records": [ { "id": "…", "idempotencyKey": "…" } ] }`

### 2.8 `PATCH /api/exec/records/:id`（`exec:write`）

```json
{ "stepId": "…或いは null" }
```

`{ "record": { "id": "…", "stepId": … } }`

### 2.9 `PATCH /api/exec/sessions/:id/steps/:stepId`（`exec:write`）

```json
{
  "isCompleted": true,
  "result": "…",
  "resultMode": "append",
  "irregular": { "isIrregular": true, "irregularNote": "…", "executedCommand": "…", "executedCommandLanguage": "shell" }
}
```

- すべて任意。`resultMode`: `replace` / `append`（既定 `append`。既存の結果の後ろに空行を挟んで足す）。`result` は 64KB まで。
- `isCompleted: true` のとき `executedAt` を現在時刻、`executedBy` をトークンの持ち主の username にする。
- 手順が `IN_PROGRESS` で、セッションが開いているときだけ。

`200`: `{ "step": <2.4 の step と同じ形> }`

### 2.10 `PUT /api/exec/sessions/:id/log`（`exec:write`）

本文は `.cast.gz` のバイト列そのもの（`Content-Type: application/gzip`）。50MB まで（超えたら 413）。
R2 に保存し、`File` に登録する。同じセッションに再送したら置き換える。

`200`: `{ "fileId": "…" }`

## 3. 本体画面用（Cookie のみ）

| メソッド・パス | 内容 |
|---|---|
| `GET /api/procedures/:id/executions` | `{ "sessions": [ { id, userId(username), deviceName, kind, target, os, startedAt, endedAt, logFileId, records: ExecutionRecord[] } ] }` |
| `GET /api/executions/:sessionId/log` | 全文ログ（`application/gzip`） |
| `DELETE /api/executions/:sessionId` | 手順の作成者または ADMIN。ログファイルも削除 |

## 4. URL スキーム

`handrail-terminal://open?procedure=<id>&origin=<本体のオリジン>`

- アプリは `origin` が設定済みの本体 URL と一致するときだけ手順を開く（一致しなければ無視して通知）。
- 手順を開いて表示するだけ。実行・記録の開始・設定の変更はしない。
