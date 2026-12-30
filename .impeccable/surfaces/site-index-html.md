---
version: 2
slug: "site-index-html"
primary_target: "site/index.html"
related_targets: ["site/features/index.html", "site/install/index.html", "site/changelog/index.html", "site/404.html"]
---

# Bracer website (site/)

Scope: Persuade, then inform. Visitor: a developer deciding whether to try an early editor for Windows or Linux. Actions: download it, or read the source.

## Direction contract

THESIS: The website is the editor. Its two colour schemes are Bracer Light and Bracer Dark, value for value, and it follows the visitor's system setting with a switch in the header.

LAYOUT: The editor's window: an outline on the left, the document in the middle, a minimap of the page on the right (from 85rem). Below that the minimap goes; below 64rem the outline becomes "On this page"; below 48rem the links go into a menu.

COLOUR: Tokens in `site/css/site.css` come from `crates/forge-core/src/theme.rs`. Syntax colours only for code, shortcuts, marks of state, the logo's bars and the minimap.

TYPE: Geist for everything, Geist Mono only for code and keys.

MEMORABLE MOMENT: The minimap is real: it is drawn from the page, and a click or drag moves the page. The logo's bars type in once on load.

PICTURES: Real screenshots only, in a light and a dark version, cropped (not shrunk) on small screens.

COPY: Plain sentences. Claims come from README.md and docs/releases. What is missing is said on Home and in full on Features.
