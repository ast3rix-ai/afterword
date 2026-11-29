# Contributing to Afterword

Thanks for helping. Afterword aims to stay small and calm: three states (drop or record, processing,
notes with chat), no settings needed to start. Changes that keep it that way are the easiest to merge.

## Before you start

- For anything bigger than a fix, open an issue first and describe the problem you want to solve.
- Read [`SPEC.md`](SPEC.md). The v1 non-goals (calendar integration, bots joining calls, cloud sync,
  accounts, team sharing) are deliberate.

## Set up

You need Node.js 22, Rust (stable) and, on Windows, the Tauri prerequisites. Ollama is recommended for
local notes and chat.

```powershell
npm install
powershell -File scripts/fetch-binaries.ps1 -Dest src-tauri\binaries
npm run tauri dev
```

## Pull requests

- Keep each pull request to one change, with a short description of what and why.
- Run the tests that cover your change (`npm test`, `cargo test`) and say what you checked.
- UI changes: include before and after screenshots in light and dark mode, and use sample data only.
- New UI strings go in `src/i18n/<lang>.json`; English and Slovak must both be complete.
- Never commit recordings, transcripts or API keys. Keys belong in the OS keychain.

## Privacy rule

Afterword is local by default. A change must not send audio, transcripts or notes anywhere unless the user
has picked a provider and entered their own key for it.

## License

By contributing you agree that your contributions are licensed under the [MIT License](LICENSE).
