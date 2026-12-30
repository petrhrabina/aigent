# Builders

Centrální vývojový nástroj: board úkolů, odpracovaný čas, fakturace a code review přes agenty.

```sh
task service:install   # server na 5601 a web na 5198, spustí je i po přihlášení
task build   # postaví web a rozšíření Raycastu do dist/
task check   # všechny kontroly
task test    # testy
```

Dokumentace je v [assets/docs/](assets/docs/overview.mdx). Web na http://localhost:5198 ukazuje Board, Timelogger, Invoices, Cron a Sync.
