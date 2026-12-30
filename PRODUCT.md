# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Stack

Static HTML/CSS/JS in a `site/` folder with separate CSS, JS and assets (user's choice). No build step. Four pages: Home, Features, Install, Changelog.

## Users

Developers who live in an editor all day and are willing to try an early-stage one: Rust and systems programmers, people who like fast native tools (Zed-class), and VS Code users who want familiar editing without Electron.

## Product Purpose

Bracer is an original, GPU-rendered code editor written in Rust on GPUI, aiming for Zed-class responsiveness with VS Code-style editing. Success for the landing page: a visitor understands what Bracer is and what it already does, and downloads it for Windows or Linux, or reads the source. News of new versions comes from GitHub release notifications; there is no email list.

## Positioning

A native Rust/GPUI editor that still installs VS Code extensions from Open VSX and runs their code in a Node extension host, with VS Code command ids and keybindings, so switching costs little. For Windows and Linux; there is no macOS version.

## Operating Context

Windows 10/11. Per-user installer (no admin), Start menu entry, optional "Open with Bracer" and PATH. Settings in `%APPDATA%\Forge`. Unsigned installer (SmartScreen may warn). Linux: a `.deb`, a `.tar.gz` and `site/install.sh`; not yet tried on a real Linux desktop.

## Capabilities and Constraints

Documented in README.md: multi-cursor and VS Code-style editing, find/replace and Find in Files, Quick Open and Command Palette, LSP features (diagnostics, completion, hover, go to definition, references, rename, quick fix, format), source control view, Markdown preview, split editors and tab menus, resizable panels, debugging for Python, Node and Rust, integrated terminals, minimap, word wrap, three themes, settings/keybindings JSON, extension install from Open VSX or .vsix with a partial `vscode` API, AI-written commit messages (OpenAI key, DPAPI-encrypted, staged diff only, on request), highlighting for 29 languages. Only a part of the `vscode` API exists; webviews and notebooks are not supported. Free and open source under MIT (Cargo.toml).

## Brand Commitments

Name: Bracer. Logo: `assets/bracer-logo.svg` (syntax-coloured lines of code with a text caret on a dark tile); icon `assets/bracer.ico`. Repository: https://github.com/sukantamajhi/forge-ide. Claims limited to what README.md states.

## Evidence on Hand

Releases on GitHub. Real screenshots of 0.5.0, light and dark, in `site/assets/shots/`. No testimonials, customers, benchmarks or pricing exist: do not fabricate.

## Product Principles

- Say only what the README says; show the real editor doing real things.
- Native speed is the reason to try it; VS Code familiarity is the reason to stay.
- Be plain about what is not built yet.
- Two doors: download, or read the source.

## Accessibility & Inclusion

None specified beyond standard web accessibility (contrast, keyboard, reduced motion).
