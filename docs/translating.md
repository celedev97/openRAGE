# Translating OpenRAGE

Translations are welcome, including corrections and contributions covering only part of a
language. You do not need Rust or a local OpenRAGE build to translate. The English interface
is the source; the application bundles gettext `.po` catalogs into the executable.

## Contributing a translation

1. Check for an existing translation issue or pull request so you can coordinate with other
   speakers. For a new language, open a translation issue with its language code and native
   name. Prefer a shared language (`es`) unless regional differences justify separate catalogs.
2. Open `crates/openrage-ui/i18n/<language>/LC_MESSAGES/openrage-ui.po` in a gettext editor
   such as [Poedit](https://poedit.com/). Change the translated text (`msgstr`), keeping the
   English source (`msgid`) unchanged. For a new language, use Poedit's **Create new
   translation** command with
   [`openrage-ui.pot`](../crates/openrage-ui/i18n/openrage-ui.pot), select the language, and
   save the result under the same directory pattern. No Rust changes are required from the
   translator; a maintainer adds the language to the selector.
3. Translate as much as you can. Leave unknown entries empty. Mark uncertain suggestions as
   fuzzy/needs review, so they are not shown to users. Empty, missing and fuzzy translations
   fall back to English. A small, reviewed contribution is useful on its own.
4. Open a pull request targeting `develop` containing the `.po` changes. Sign off your commits
   with `git commit -s` under the [project's DCO](../CONTRIBUTING.md#developer-certificate-of-origin).
   Include the language/region, which screens you checked, and whether machine translation
   was used. Translations use the GUI's GPL-3.0-only licence. Keep other translators' credits;
   update `Last-Translator` when appropriate.
5. A maintainer checks CI and a fluent speaker reviews the wording. If you can run OpenRAGE,
   select your language in **Settings → Appearance → Language** and check long labels,
   dialogs and placeholders. Screenshots of layout problems are helpful. Machine-generated
   translations need human review too.

For a small correction, a translation issue with the English text, proposed wording and
screen name is also welcome; a pull request is not required to report a problem. Submit
`.po` sources in translation PRs, without generated `.mo` files or unrelated formatting changes.

### Translation rules

- Preserve placeholders such as `{}` and `{0}` exactly, including their counts. They stand
  for file names, counts or other values supplied by the program.
- Preserve file extensions, format names, keyboard shortcuts, URLs and product names such
  as GTA V, OpenRAGE, DDS, glTF and openFormats.
- Keep Markdown, bullet lists, and meaningful line breaks. Use concise wording for buttons;
  use consistent terms for archives, textures, extraction, editing and read-only access.
- Translate the English meaning directly. Ask in the issue/PR when a label lacks context,
  giving the English label and the window where it appears. The POT includes source locations.
- Do not change English source strings or translate unrelated game data in a catalog PR.
  The search language for game text is independent of the interface language.

## Checks

CI checks translation changes. To run the same check locally, install Python 3 and GNU
gettext (`msgfmt`), then run from the repository root:

```sh
python3 dev/check-translations.py
```

This validates catalogs and placeholders and reports coverage. Missing/fuzzy translations
are allowed, so a new English UI string does not block unrelated work until every translator
is available. To require full coverage (for example during a translation release review):

```sh
python3 dev/check-translations.py --require-complete
```

The language-switching tests also cover regional locales and existing secondary windows:

```sh
cargo test -p openrage-gui i18n::tests
```

The current catalog covers Slint interface text. Rust-generated diagnostics, file metadata,
and plugin-provided text retain their source language.

## Maintainers: updating the template

Keep the checked-in POT synchronized when changing `@tr(...)` strings. Install the
`slint-tr-extractor` version matching the project's Slint dependency (currently 1.19.1):

```sh
cargo install slint-tr-extractor --version 1.19.1 --locked
slint-tr-extractor --no-default-translation-context crates/openrage-ui/ui/*.slint crates/openrage-ui/ui/windows/*.slint crates/openrage-ui/ui/components/*.slint -o crates/openrage-ui/i18n/openrage-ui.pot
```

Slint's implicit component context is disabled, so repeated English labels share a
translation. Keep extractor changes limited to the intended source updates. Update each
existing catalog from the new POT with GNU gettext, for example:

```sh
msgmerge --update --previous --backup=none crates/openrage-ui/i18n/de/LC_MESSAGES/openrage-ui.po crates/openrage-ui/i18n/openrage-ui.pot
python3 dev/check-translations.py
```

Run `msgmerge` for every language; review fuzzy entries before treating them as translated.
CI fails if the POT's source strings differ from the current Slint source. Before publishing
an added language, review its useful coverage and its wording; append its language code to
`LANGUAGES` in `crates/openrage-gui/src/i18n.rs`, append its native name to the settings
selector in `crates/openrage-ui/ui/windows/settings.slint` in the same order, and extend
the locale/switching tests. Preserve existing selector indices. The catalogs currently include German (`de`) and neutral Spanish
(`es`); English (`en`) uses the source strings.

## If the translation community grows

The PO/POT layout also works with [Weblate's gettext support](https://docs.weblate.org/en/latest/formats/gettext.html).
A future Weblate component can use:

- Source branch: `develop`.
- File format: bilingual GNU gettext PO.
- File mask: `crates/openrage-ui/i18n/*/LC_MESSAGES/openrage-ui.po`.
- Template for new translations: `crates/openrage-ui/i18n/openrage-ui.pot`.
- English as the source language; PO catalogs remain the source of truth in Git.
- Translation submissions as pull requests, with CI and human review before merging.

Weblate supports browser-based translation and [GitHub pull-request integration](https://docs.weblate.org/en/latest/admin/code-hosting.html).
Before enabling its bot, arrange contributor sign-off in a way that satisfies the project's
DCO check. The repository is ready for that workflow, but no external translation service
or bot is configured by this change. Avoid parallel, independently maintained copies of the
same catalog in a translation service and Git.
