# spec/service

外部実行契約（仕様 11.4）の schema。説明と試験は `reports/p4-service.md` にある。

| ファイル | 内容 |
|---|---|
| `config.schema.json` | 起動する側が用意する設定。信頼する |
| `request.schema.json` | 実行要求。信頼しない |
| `result.schema.json` | 結果。`xnr run`、`xnr diff` と同じ形 |
| `describe.schema.json` | `xnr describe` の出力 |

取消は、`xnr invoke` の標準入力に要求に続けて `{"cancel": "REQUEST_ID"}` を送る。
