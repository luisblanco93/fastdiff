---
name: fastdiff
description: A flat, dark, compact desktop review bench where source code is the only loud thing.
colors:
  slate-ink: "#181B21"
  deep-moss: "#1B372A"
  dried-wine: "#422328"
  tide-blue: "#374E73"
  paper-mist: "#D5DCE6"
  gutter-fog: "#757F8F"
  periwinkle: "#93B4EF"
  orchid: "#C197E6"
  sage: "#A9CC94"
  lichen: "#91AA9B"
  amber: "#E5B171"
  coral: "#EB928A"
  signal-red: "#F57878"
  mint: "#6ECD91"
  steel: "#91B4D7"
  brass: "#BE9A4A"
  lime: "#58EA51"
  chrome-panel: "#1B1B1B"
  chrome-control: "#3C3C3C"
  chrome-tab: "#2B2B2B"
  chrome-hover: "#464646"
  chrome-text: "#8C8C8C"
  chrome-button-text: "#B4B4B4"
  chrome-strong: "#FFFFFF"
  chrome-selection: "#005C80"
  chrome-focus: "#C0DEFF"
typography:
  body:
    fontFamily: "Ubuntu-Light, sans-serif"
    fontSize: "12.5px"
    fontWeight: 300
  label:
    fontFamily: "Ubuntu-Light, sans-serif"
    fontSize: "9px"
    fontWeight: 300
  heading:
    fontFamily: "Ubuntu-Light, sans-serif"
    fontSize: "18px"
    fontWeight: 300
  source:
    fontFamily: "Hack, monospace"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: "18px"
rounded:
  control: "2px"
  focus: "2px"
  row: "3px"
  tab: "4px"
  window: "6px"
spacing:
  hairline: "1px"
  item-x: "8px"
  item-y: "3px"
  tab-x: "8px"
  tab-y: "4px"
  tree-indent: "16px"
  control-height: "24px"
  gutter: "64px"
components:
  tab:
    backgroundColor: "transparent"
    textColor: "{colors.chrome-text}"
    rounded: "{rounded.tab}"
    padding: "4px 8px"
    height: "24px"
  tab-active:
    backgroundColor: "{colors.chrome-tab}"
    textColor: "{colors.chrome-strong}"
    rounded: "{rounded.tab}"
    padding: "4px 8px"
    height: "24px"
  toolbar-button:
    backgroundColor: "{colors.chrome-control}"
    textColor: "{colors.chrome-button-text}"
    rounded: "{rounded.control}"
    height: "18px"
  toolbar-button-selected:
    backgroundColor: "{colors.chrome-selection}"
    textColor: "{colors.chrome-focus}"
    rounded: "{rounded.control}"
    height: "18px"
  tree-row:
    backgroundColor: "transparent"
    textColor: "{colors.chrome-button-text}"
    rounded: "{rounded.row}"
    height: "24px"
  tree-row-selected:
    backgroundColor: "{colors.chrome-selection}"
    textColor: "{colors.chrome-focus}"
    rounded: "{rounded.row}"
    height: "24px"
  diff-row-context:
    backgroundColor: "{colors.slate-ink}"
    textColor: "{colors.paper-mist}"
    typography: "{typography.source}"
  diff-row-addition:
    backgroundColor: "{colors.deep-moss}"
    textColor: "{colors.paper-mist}"
    typography: "{typography.source}"
  diff-row-deletion:
    backgroundColor: "{colors.dried-wine}"
    textColor: "{colors.paper-mist}"
    typography: "{typography.source}"
  diff-row-match:
    backgroundColor: "{colors.tide-blue}"
    textColor: "{colors.paper-mist}"
    typography: "{typography.source}"
---

# Design System: fastdiff

## Overview

**Creative North Star: "The Reading Bench"**

fastdiff is a dark, flat workbench built for one job: reading source changes and returning to development. The chrome is neutral gray and recedes; the only saturated surfaces are the diff rows, a few status badges, and syntax tokens. Nothing decorates the frame, because the code is the subject.

The voice is sharp, neutral, and fast. Controls are small and exact (18px buttons, 24px rows), spacing is tight, and every state reads at a glance: selected, hovered, focused, matched. The interface answers immediately and then gets out of the way, matching the terminal-to-desktop workflow it serves.

It rejects IDE-style chrome: no activity bars, icon rails, or nested panel stacks. A review tool earns its density through alignment and restraint, not through feature-shaped furniture.

**Key Characteristics:**
- Flat panels separated by 1px hairlines; no shadows on resting surfaces.
- Six switchable themes (Default is the original dark one); meaning carried by diff background tint and +/− markers, never by chrome color.
- Monospace is reserved for source, paths, and shortcut bindings.
- Compact 24px interactive rows with keyboard focus rings on every control.
- One blue fill for selection and search matches in content.

## Colors

A neutral gray chrome frame around a cool-slate code surface, with desaturated moss and wine tints for change and a small set of soft syntax hues. In the Default theme, chrome values are inherited from egui's dark preset (`Visuals::dark()`); the app overrides none of them. The other themes are described under Themes.

### Primary
- **Tide Blue** (#374E73): The single content-level accent. Fills selected source ranges and search-match rows, in both panes and the unified view.

### Secondary
- **Periwinkle** (#93B4EF): Hunk and file header text. Marks structure inside the diff without a background.

### Tertiary
- **Deep Moss** (#1B372A): Addition rows. A dark green tint, readable under syntax color.
- **Dried Wine** (#422328): Deletion rows. A dark red tint, paired with the − marker in unified view.
- **Mint** (#6ECD91): Untracked (`+`) badge in the file tree.
- **Steel** (#91B4D7): Staged / unstaged (`S`, `U`, `S+U`) badges.
- **Signal Red** (#F57878): Conflict (`!`) badge.
- **Coral** (#EB928A): Error messages (load failures, reflog errors).
- **Amber** (#E5B171): Warnings such as the 100,000-row render limit; also the number token in source.

### Syntax
- **Orchid** (#C197E6): Keywords.
- **Sage** (#A9CC94): Strings.
- **Lichen** (#91AA9B): Comments, kept readable on every row background.
- **Amber** (#E5B171): Numbers.

### Neutral
- **Slate Ink** (#181B21): Context rows and the code surface.
- **Paper Mist** (#D5DCE6): Source text.
- **Gutter Fog** (#757F8F): Line numbers and diff markers.
- **Chrome Panel** (#1B1B1B): Panels, toolbar, status bar.
- **Chrome Control** (#3C3C3C) / **Chrome Hover** (#464646): Control fill at rest and on hover; also hairlines.
- **Chrome Tab** (#2B2B2B): Active-tab fill, quieter than a control. The other themes use their control color.
- **Chrome Text** (#8C8C8C) / **Chrome Button Text** (#B4B4B4) / **Chrome Strong** (#FFFFFF): Labels and status text, button and tree-row text, and emphasized text. The Markdown preview draws its text in #D2D2D2, because Chrome Text is too dim to read pages of.
- **Chrome Selection** (#005C80) / **Chrome Focus** (#C0DEFF): Selected control or tree row fill, and the focus ring.

### Tab kinds
One color per kind of tab, for the active tab's icon and underline, and dimmed to 50% over the panel for the icon of a hovered inactive tab. One set for dark themes, one for light, both softened toward gray so the tab stays quiet.
- **Tab Teal** (#57BBAE, light #34726D): Repository.
- **Tab Amber** (#D2AE51, light #975D30): Single file.
- **Tab Blue** (#759FD2, light #4166B8): Pull request.

### Optional theme palette
- **Brass** (#BE9A4A): Reflog commit IDs, unless Material icons are turned off.
- **Lime** (#58EA51): Reflog branch names, unless Material icons are turned off.

### Named Rules
**The Diff-Only Hue Rule.** Saturated hue belongs to diff rows, badges, and syntax (and the pull request state pill, the active tab, and review cards). Chrome stays neutral gray so change is the loudest thing on screen.

**The Pull Request State Exception.** The pull request state is a filled pill in GitHub's state colors (green open, purple merged, red closed, gray draft), with a white glyph and a white word. This is a deliberate, user-chosen exception to the Diff-Only Hue Rule: the pill is the only saturated fill in the window chrome, and its hues appear nowhere else in it. White on each fill meets 4.5:1 in every theme.

**The Active Tab Exception.** The active tab is colored by what it shows: teal for a repository, amber for a file, blue for a pull request. This is a deliberate, user-chosen exception to the Diff-Only Hue Rule, so the kind of tab is clear at a glance. The color stays in the icon and the 2px underline; the fill and the label stay neutral, and inactive tabs stay gray until hovered, when the icon alone takes the color dimmed to 50%. The three hues avoid the green, red and purple of diffs and pull request states, and the icon shape always says the same thing without color.

**The Review Card Exception.** Review comment cards are tinted with the pull request blue, so a conversation is never mistaken for code. This is a deliberate, user-chosen exception to the Diff-Only Hue Rule. The fill is a 4% tint of the panel; only the border, the reply connector, and the open card's accent carry visible blue, and outdated threads use the warning color for that word. Resolved cards are gray. Words always say the same thing as the color.

**The One Selection Blue Rule.** In the Default theme, source selection and search matches share Tide Blue. A second highlight color never competes with it. Other themes keep selection and search match as two slots, because one shared color would turn selections orange or yellow.

## Themes

Every theme fills the same slots: window chrome (panel, window, border, text, input, controls, selection, accent), code (surface, text, gutter, addition, deletion, search match, selection, six syntax colors), and status (modified, untracked, conflict, error, warning, reflog). The Default theme keeps its original values; Dark Modern, One Dark Pro, Dracula, Catppuccin Mocha, and GitHub Light take the official colors, with diff backgrounds blended from the official translucent fills over each theme's editor background.

**The Readability Over Fidelity Rule.** A contrast test enforces 4.5:1 for text and syntax over context, addition, and deletion rows (3:1 for the gutter and for syntax over matches and selections) and 4.5:1 for messages and badges over the panel, for the white label of the pull request state pill over its fill, and for the title on the active tab (3:1 for its icon and underline, 2:1 for the dimmed icon of a hovered inactive tab, whose shape and name say the same thing). A failing color moves lighter in a dark theme and darker in a light one, keeping its hue, and its source comment names the official value.

## Typography

**UI Font:** Ubuntu-Light (egui `default_fonts`, with system fallback)
**Source Font:** Hack (egui `default_fonts` monospace)

**Character:** A light, quiet sans for chrome paired with a sturdy monospace for code. The sans stays small so the source column carries the visual weight.

### Hierarchy
- **Source** (400, 13px default, 18px row): Diff and document text. User-adjustable with Ctrl+- / Ctrl++; row height is font size + 5.
- **Body** (300, 12.5px): Buttons, tabs, tree labels, status text, notices.
- **Heading** (300, 18px): Reserved by egui; not used in the main shell.
- **Label** (300, 9px): Small hints, match counts, duplicate-tab folder names, key hints.
- **Path / shortcut** (monospace, text-style size): The selected file path above the content and bindings in Help.

### Named Rules
**The Monospace Is Source Rule.** Monospace marks source, paths, and key bindings. Buttons, tabs, and status text stay proportional.

**The Two Scales Rule.** UI scale (0.75×–2.0×, UI − / UI +) and source font size are independent controls and stay independent.

## Layout

A single-window shell: tab strip (tabs left, window-wide UI scale and Help right) and toolbar on top, a resizable left sidebar, a central diff or document, and a status bar below. The window opens at 1100×720 and will not shrink below 640×400.

- **Sidebar:** 260px by default, 140px minimum, capped at 40% of window width. Holds the filename filter, the changed-file tree, and the collapsible Reflog (40% of sidebar height when open, drag-resizable).
- **Rhythm:** interactive rows are 24px (tabs, tree rows, tab close targets); Reflog rows are 22px; item spacing is egui's 8×3.
- **Diff:** both panes share one vertical scroll position; each pane scrolls long lines horizontally with a fixed 64px gutter. Below 640px of diff width side-by-side becomes unified; it returns at 680px.
- **Context folding:** unchanged runs longer than 8 lines collapse to 3 lines at each edge plus a fold row.
- **Toolbar rows:** one row from 480px of width; below that, search on the first row and the Git views on the second. A tab opened for one file has no Git views. egui cannot wrap widget groups, so the break is an explicit threshold.
- **Path row:** above the content, the selected path (truncated, monospace) at the left, Side by side | Unified (not in a tab opened for one file), Preview (Markdown and SVG only) | Source at the right. A pull request tab has no Source. Below 360px of panel width the layout choice moves to a second row. It is always shown. There is no Copy button: right-clicking the path, or a file in the tree, opens a context menu with Copy path and, for the shown file, Copy comparison / Copy patch / Copy source (hover text on the path: "Right-click to copy"). Keyboard copy shortcuts are unchanged.
- **Density:** compact by default; controls are reflowed, never hidden.

## Elevation & Depth

Flat by default. Depth comes from 1px hairlines between regions and from tonal fills on state (hover, selection, match). Resting surfaces never cast shadows; the only shadows are egui's defaults on floating elements: the Help window, menus, and tooltips.

### Named Rules
**The Flat-By-Default Rule.** Surfaces are flat at rest. Hairlines separate regions; shadow appears only on floating elements.

## Shapes

Near-square. Controls and focus rings use a 2px radius, tree rows 3px, window and menus 6px. Tabs round only their top corners (4px) and sit on a 2px underline when active. Icons are drawn as simple outlines (folder, document, pull request, plus, disclosure triangle, branch glyph in the status bar only); in the tree, folders and known file types use bundled Material icons unless these are turned off in the Settings menu.

## Components

Compact and utilitarian: small, unadorned, every state legible.

### Tabs
- **Shape:** top corners 4px, flat bottom, 24px label height with 8×4px padding.
- **Identity:** an 11px drawn icon before the name: folder for a repository, document for a file, pull request glyph (two branch dots joined on the left, a third on the right with a bent line and arrowhead) for a pull request, named `#123` with the title when known (the glyph already says it is a pull request); its hover text is `Pull request #123: title`. Tabs never show the branch (names can be very long); the branch stays in the status bar.
- **Default:** transparent, Chrome Text label, truncated between 48px and 180px. Tabs with the same name add as many parent folders as it takes to tell them apart, in small weak text capped at 140px.
- **Active:** Chrome Tab fill, Chrome Strong label, and an icon and 2px underline in the tab kind's color: teal for a repository, amber for a file, blue for a pull request.
- **Close:** a drawn ✕ inside a 24px target, always present; weak on inactive tabs until the tab is hovered. On the ✕ itself it goes halfway from Chrome Text to Chrome Strong, never to full white. Focus draws a 2px-radius ring.
- **Open a pull request (+):** a 24px target with a drawn plus after the last tab. Weak until hovered, focused, or open; it opens a small popover under it with one text field ("Paste a pull request link or number"), an inline error in the error color, and a weak line naming the repository a bare number means (or just "Enter to open"). A link works in any tab; a number in a tab with no repository shows the inline error. Enter submits; Esc or a click outside closes. The popover is a floating element, so it may carry egui's popup shadow.
- **Window controls:** UI −, zoom percentage, UI +, and Help sit at the right end of the tab row.

### Toolbar buttons
- **Shape:** 2px radius. Plain buttons (the search arrows) have a Chrome Control fill; the Git view, layout and Preview / Source choices are frameless until selected.
- **Selected (All / Unstaged / Staged / Unpushed / Side by side / Unified / Preview / Source):** Chrome Selection fill with Chrome Focus label. While the file is shown without its diff, Preview or Source is selected and no Git view or layout is; a click on either layout returns to the diff.
- **Disabled:** dimmed; Preview and Source are disabled for a deleted file.
- **Pull request button:** in a pull request tab, one selected-style button ("PR #123" with the pull request glyph) stands where the Git view buttons are, because a pull request has one view. The toolbar reads search, then this button. It has no action, a focus ring, and the hover text "Pull request #123".
- **Search arrows:** Previous / Next match, 20px, drawn as up/down chevrons (egui's default fonts have no arrow glyphs) and flush against the search field with a 1px gap.
- **Small buttons:** UI − / UI +, Help use egui's small style (about 15px high).

### File tree rows
- **Style:** 24px rows, 16px indent per level, disclosure triangle for folders, icon, label truncated with an ellipsis, right-aligned status badge.
- **Hover / selected:** 3px-radius fill (Chrome Hover, then Chrome Selection with Chrome Focus text).
- **Badges:** `!` Signal Red, `+` Mint, `S` / `U` / `S+U` Steel.

### Diff rows
- **Gutter:** 64px, Gutter Fog, line number plus `+` / `−` marker in unified view.
- **Fills:** Deep Moss for additions, Dried Wine for deletions, Slate Ink for context, Tide Blue for search matches.
- **Headers:** Periwinkle monospace text, no background.
- **Fold row:** an expandable stand-in for hidden context.

### Image view
- **Layout:** pictures, captions, and comparison headings are centered in their column, and a lone file is also centered vertically. A caption sits above each picture (`Before · 120 × 80 · 3.4 KB`, or `120 × 80 · 3.4 KB` for a lone file). Side by side makes two columns, Unified and a narrow window stack them, and a tall view scrolls vertically.
- **Picture:** shrunk to fit its column and the panel, never enlarged, over an 8px checkerboard of two neutral grays derived from the panel color. Each picture carries its caption as its accessible label.
- **Failure:** a warning-colored message in place of one picture; the other side still draws.

### Inputs
- **Style:** egui text edit; the toolbar search is 150px wide, the filename filter fills the sidebar width with a drawn magnifier.
- **Focus:** Chrome Focus ring.

### Pull request header
- **Rows:** two 24px rows above the path row, flat, closed by a hairline. First: glyph, `#123` (weak), the state pill, then the title (strong, truncated, full text on hover), so the state sits right after the number and the title takes the rest. Second, one truncating line: `octo wants to merge fix into main` (merged: `octo merged fix into main`; closed: `octo wanted to merge fix into main`; without an author, `fix into main`). The author and connecting words are weak, the branch names use the normal text color; the UI font has no arrow glyphs, so it uses words.
- **State pill:** 20px tall, fully rounded (radius 10px), filled with the state color, 8px side padding, an 11px white glyph and the state word in white 4px apart. Open green, merged purple, closed red, draft gray (dark fills: #238636, #8957E5, #DA3633, #6E7681; light fills: #1F883D, #8250DF, #CF222E, #59636E). Glyphs are drawn like the pull request icon: open is the plain icon, merged joins the right dot to the left line with a curve, closed ends the right line in a cross, draft dashes the right line. A contrast test enforces white on each fill at 4.5:1 in every theme.

### Review comment cards
- **Placement:** between diff rows, under the commented line, aligned with the code column of its side; at most 640px wide. A card covers whole diff rows, and the commented line is never folded away.
- **Header:** 24px, the whole bar toggles the card: disclosure triangle, who and when, then at the right the facts (Resolved, the commented lines, or the line an outdated thread was on) and, when open, Open on GitHub. A closed card shows the first line of the comment, the number of comments, and who wrote last.
- **Replies:** indented 24px (16px in narrow cards) with a connector line from the first comment, because GitHub's replies all answer the first one. Each person has a 16px circle with initials, never a downloaded photo; the pull request's author has an Author tag.
- **Suggested changes:** added lines on the addition tint with `+` and a Copy button.
- **Threads without a line:** one bar above the diff opens the outdated and whole-file threads; outdated ones show the code they were written on.
- **Finding:** a comment glyph and count at the right of a tree row, and the count with two arrows at the right end of the pull request header's title row. A loading problem is a short label in the warning color there, with the reason on hover.

### Status bar
- **Style:** small text; branch glyph and name (max 360px or half the window), or the pull request glyph and source branch in a pull request tab, spinner while loading, changed-file count and root, key hints only at 900px or wider.

## Do's and Don'ts

### Do:
- **Do** keep chrome neutral and let diff tints and syntax carry all color.
- **Do** pair addition and deletion tints with the `+` / `−` marker in the unified view.
- **Do** keep interactive rows at 24px and give every control a visible keyboard focus ring.
- **Do** keep selection and search matches on Tide Blue (#374E73).
- **Do** keep UI scale and source font size as separate controls.

### Don't:
- **Don't** import IDE-style chrome: activity bars, icon rails, or nested panel stacks.
- **Don't** add shadows to resting surfaces; reserve them for Help, menus, and tooltips.
- **Don't** use saturated color in chrome that could be mistaken for diff meaning.
- **Don't** set proportional text in monospace or source text in the UI font.
