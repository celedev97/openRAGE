# Contributing to OpenRAGE

Thanks for wanting to help! Bug reports, ideas, documentation, testing on your own game and code are all welcome.

## Talk to us

- **Fluxer:** [fluxer.gg/rqEWlEQm](https://fluxer.gg/rqEWlEQm) for questions, help and development.
- **GitHub Issues:** for bugs that can be reproduced and for feature requests. Please use the templates.

For bigger changes (a new game, a new archive format, a large refactoring), open an issue or ask on Fluxer first, so that we can agree on the approach before you put a lot of work in.

## Pull requests

- Work goes into **`develop`**; `main` only takes releases. Please target `develop`.
- Keep pull requests focused: one feature or fix each. Large changes are easier to review in several smaller steps.
- `cargo live` builds and starts the explorer for trying out changes. It reads the windows from the `.slint` files when it starts, so after a first build a change takes seconds instead of minutes. Releases compile them in.
- Run `cargo fmt --all --check` and `cargo test` before opening the pull request.
- When you change a file parser, it is worth fuzzing it for a while: see [`fuzz/README.md`](fuzz/README.md).
- Update the documentation in the [website repository](https://github.com/openRAGE-org/website) when the change affects users.

Building from source, the build environment and the project layout are described on the [development page](https://openrage.dev/development/).

## What we cannot accept

OpenRAGE contains no game files and no encryption keys, and it has to stay that way. Please never commit or attach:

- game files, executables or encryption keys,
- assets extracted from a game (models, textures, sounds, …),
- leaked or otherwise unlawfully obtained material.

Large generated files, such as name dictionaries, should be discussed first; they may be better shipped separately.

## Licences and sign-off

OpenRAGE has three licences, depending on the part of the project:

| Part | Licence |
|---|---|
| Everything not listed below | GPL-3.0-only |
| `crates/rage-tfit2` | AGPL-3.0-only |
| Plugin interface and test plugin (`crates/openrage-plugins/wit`, `plugins/`); the SDK and example plugins are in [openRAGE-org/openrage-plugins](https://github.com/openRAGE-org/openrage-plugins) | MIT OR Apache-2.0 |

**Your contribution is licensed under the licence of the files you change** ("inbound = outbound"). You keep your copyright; there is no contributor licence agreement (CLA).

### Developer Certificate of Origin

Every commit has to be signed off under the [Developer Certificate of Origin 1.1](https://developercertificate.org/). With the sign-off you confirm that you wrote the change yourself, or otherwise have the right to submit it under the project's licence. Add it with `-s`:

```sh
git commit -s -m "Your message"
```

This adds a line with your name and e-mail address to the commit message:

```
Signed-off-by: Your Name <you@example.com>
```

A check on every pull request makes sure each commit carries a sign-off with its author's e-mail address. Use a name you are known by; a pseudonym is fine. Forgot it? `git commit --amend -s` fixes the last commit, `git rebase --signoff develop` all commits of your branch.

### Code from elsewhere

- Code from other projects is welcome if its licence is compatible with the part you add it to. Keep its copyright notice, name the source in the commit message and add it to [NOTICE.md](NOTICE.md).
- Do not copy code whose licence is unknown or incompatible, and no code decompiled or copied from a game or from closed-source tools. Findings from reverse engineering (how a format is laid out) are fine; describe them in your own code.
- New dependencies must pass the licence check (`cargo deny check licenses`, also run in CI).

## Interface translations

Help translate the interface or improve existing wording: see the
[translation guide](docs/translating.md). It covers PO editors, new languages, partial
contributions, checks and review. Translators can submit catalog-only pull requests to
`develop`; no Rust build is required. English, German and Spanish are available in
**Settings → Appearance → Language**. The language choice is saved as `ui_language=en`,
`de` or `es`; an absent setting follows the system language, falling back to English.
