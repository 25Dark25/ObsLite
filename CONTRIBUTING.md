# Contributing to Tinycorder

Thanks for helping. I maintain Tinycorder on my own, on a best-effort basis, so answers can take a
few days.

## Reporting a bug

Open an issue with the *Bug report* form. The version, the system, how it was installed and the
steps that make it happen save a lot of back-and-forth. *Report a bug*, in Tinycorder's *Help* menu
and at the bottom of its Settings, opens the form with the version, the system and how it was
installed already filled in, and in versions after 1.3.0 it first shows more details to paste there.
Security problems go privately through [SECURITY.md](SECURITY.md), never in a public issue.

## Proposing a feature

Tinycorder's purpose is to record the screen with as little CPU, memory and disk as possible, so
some features are declined on purpose: streaming, scenes, AV1 and H.265, a virtual camera,
multistreaming, on-screen overlays and, for now, new interface languages. Small fixes can go
straight to a pull request. For a new feature, setting or part of the interface, open an issue
first, describe the problem it solves and wait for a yes before writing the code, so no work is
lost on a pull request that cannot be merged.

## Pull requests

What a pull request needs is the change, a test where one is possible, and a short description.
I do the rest when merging: the changelog, translations you cannot do and measurements you cannot
make.

- One topic per pull request. Say what changes and why, how you tested it, what you could not
  test (for example the other operating system), and in a sentence what users will notice.
- Build and test as described in [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md), and
  run before pushing:

  ```sh
  cargo test --locked
  cargo clippy --locked --all-targets -- -D warnings
  ```

  You only need to build on your own system: CI runs the same on Windows and Linux, with Rust
  1.95 and stable, plus `cargo deny`, the MSI and the Flatpak. The macOS code (experimental; see
  the README's macOS section) is checked with clippy, and built and tested on a Mac if you change it.
  If a macOS job says "cancelled", GitHub had no Mac free: it is not your change. Until your
  first pull request is merged, CI starts once I approve the run, so it can take a while.
- New behaviour comes with a test where it can be tested without a screen or a device, named
  after what it checks. Changes that only a person can check (capture, encoding, the interface)
  say what was tried by hand.
- Tinycorder is meant to stay light. If a change runs on every frame or audio packet, say so, and
  if you can, measure CPU and memory while recording, and the size of `tinycorder.exe`, before and
  after. If you cannot, say that too: I measure it before merging.
- Every text in the interface goes through `tr!` with Spanish and English (if you do not speak
  Spanish, write the English text in both and say so). The other languages are in the tables in
  `src/i18n/`: add them if you can. If not, leave them out and say so; the test that checks them
  fails until I add them before merging, which is expected.
- Keep labels short: every language has to fit the same dialogs.
- Please do not edit [CHANGELOG.md](CHANGELOG.md) or [docs/TESTING.md](docs/TESTING.md): I
  write the changelog line from what users will notice, and the results of what was tried.
- The code is not formatted with rustfmt, and `rustfmt.toml` turns formatting off so that
  `cargo fmt` and format-on-save leave it alone. Please do not reformat code you do not change.
- New dependencies need a good reason, as they add to the size and to what has to be trusted;
  their licenses must be accepted by `deny.toml`.

Code written with an AI assistant is welcome on the same terms (most of Tinycorder was): you have
read it, built it and tested it, and you say so in the pull request. If you have not reviewed it
yourself yet, open the pull request as a draft and mark it ready once you have.

By contributing you agree that your contribution is licensed under the [MIT license](LICENSE).
