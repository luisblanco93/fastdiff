# Changelog

User-facing changes to fastdiff. Release notes are taken from the matching version section, so write each entry for someone installing or updating the app. Versioning and release rules are in [docs/releasing.md](docs/releasing.md).

## [Unreleased]

### Fixed

- The installed `dff` command now accepts `--pr` and `--color-theme`, and opens a pull request link as a pull request instead of a folder. In 1.5.0 they failed with `unrecognized arguments`. Run `dff --update` to get the fix.

## [1.5.0] - 2026-12-13

### Added

- Review a GitHub pull request with `dff https://github.com/<owner>/<repo>/pull/<number>` or `dff --pr <number>`. The pull request's changed files open in a tab with the same diff view as Unpushed. The commits are fetched with Git into private `refs/fastdiff/` refs, so your branches and working tree are untouched. With the GitHub CLI (`gh`) installed and signed in, the tab shows the title, author, state, and target branch. Press F5 to fetch again. A pull request tab has its own icon, a header with the title, state, and branches, and a + button after the last tab opens another pull request from a link or number; pasting a pull request link outside a text field does the same. The state shows as a GitHub-style pill, and a Markdown file of the pull request can be previewed rendered from its head commit.
- A pull request link now opens even when the repository has no clone. fastdiff downloads a private copy with Git in your cache folder (inside Linux for WSL tabs) and shows the pull request in a normal tab; the status bar shows where the copy is. It keeps the last 3 repositories you opened this way and deletes the least recently opened copy when a fourth is needed; a copy used by an open tab is never deleted. Private repositories use your Git credentials, then `gh auth login`. Links work from any folder, including a folder outside Git, and two links to the same pull request share a tab. `dff --uninstall` removes the copies; you can also delete the `pull-requests` cache folder yourself.
- Review comments of a GitHub pull request now show as cards under the lines they are about, with replies indented, suggested changes ready to copy, and an **Open on GitHub** link to answer. Resolved threads start closed, and outdated ones are in a group above the diff with the code they were written on. The tree and the header count unresolved threads, and Ctrl+Shift+Up and Ctrl+Shift+Down move between them. This needs the GitHub CLI (`gh`), installed and signed in; fastdiff only reads comments.
- Images now show as pictures. `fastdiff logo.png`, or **Source** on an image in the changes list, opens the picture with its size in pixels and its file size. The diff of a changed image shows **Before** and **After**, each with its size, side by side or stacked to match the layout you chose. A new image shows only After and a deleted one only Before. It works in All, Unstaged, Staged, and Unpushed, and editing the image on disk updates the view without F5.
- PNG, JPEG, GIF (first frame), WebP, BMP, and ICO are supported. Pictures shrink to fit and are never enlarged, with a gray checkerboard behind them to show transparency. Images over 10 MiB or 64 megapixels, damaged images, and Git LFS pointer files show a short message for that side, and the other side still shows. Zoom and pixel comparison are not included.
- The Markdown preview shows local images, written as `![](docs/a.png)` or `<img src="docs/a.png">`. In a repository only its own images show, and in a pull request tab they come from the pull request. Images from the web stay placeholders.
- SVG files have **Preview** and **Source**, like Markdown files, also in pull request tabs.
- The helper protocol is now 7. Update the Windows GUI and the WSL helper together.

### Changed

- Middle-click a diff, file, preview, or image to scroll it by moving the mouse up or down, as in Notepad; click again to stop. Holding the middle button works too.
- **Scroll speed** in the **Settings** menu sets how many lines one step of the mouse wheel moves, from 1 to 20, and scales middle-click scrolling. The default is 3 lines, slightly more than before.
- The **Theme** menu is now called **Settings**, with its options grouped and aligned. It scrolls when the window is too small to show it all. Ctrl+K then Ctrl+T still opens it.
- Material file icons and the colored reflog are now on by default. To turn them off, untick **Enable Material Icons** in the **Settings** menu; the choice is saved. `--theme` is only needed to turn them on for one window while the box is unticked.
- The active tab is now colored by what it shows: teal for a repository, amber for a file, and blue for a pull request. Inactive tabs stay gray, and show a dimmed version of their color while the pointer is over them. The close control brightens less when hovered, and the active tab has a darker background in the Default theme.
- Copy path, patch, and source now open from a right-click on the path above the content or on a file in the tree, instead of a Copy button in the path row. The copy shortcuts are unchanged.
- **Source** replaces **Full file** and **Git Diff**. It is available for every file in the changes list and shows the file without its diff; Markdown files also keep **Preview**. The changes list now stays visible beside the file; click **Side by side**, **Unified**, a Git view, or a file in the list, or press Ctrl+1–4, to return to the changes. A tab opened for one file with `fastdiff <file>` now shows only that file; open the repository to see its diff.
- YAML front matter at the top of a Markdown file now shows in the preview as a table, as in VS Code, instead of one large heading.
- Text in the Markdown preview is brighter in the Default theme.

### Fixed

- The selected tab is scrolled fully into view, close button included, also when its name grows after it opened, such as a pull request whose title arrives later.
- Alt+Up and Alt+Down in a pull request tab now load the file they select. Before, the diff of the previous file stayed until you clicked the new one.
- Double-clicking to select a line no longer needs two very quick clicks, and an extra quick click no longer clears the selection.
- **UI −** and **UI +** move to the next multiple of 10%, so zooming back from the 75% minimum reaches 100% instead of 105%.

## [1.4.2] - 2026-12-09

### Added

- Drag a tab along the tab strip to reorder it. Neighbouring tabs slide aside as it passes them, and the pointer shows a hand while dragging.
- A link to a local file in the Markdown preview, such as `docs/usage.md` or `../README.md`, now opens that file in a fastdiff tab, or switches to it if it is already open. Links resolve from the folder of the shown file, and a link starting with `/` resolves from the repository root. Links to a network share or another scheme are still ignored.

### Changed

- The Markdown preview looks more like VS Code: a wider 1280 px reading column, headings sized clearly apart from H1 to H6 with a line under H1 and H2, and top-level lists indented with their bullets and numbers lined up with the item text.
- The "No upstream commit" note about the Unpushed view no longer shows while a tab shows a whole file or the Markdown preview.

## [1.4.1] - 2026-11-24

### Changed

- The app version (for example `v1.4.1`) now shows at the right end of the status bar, so a screenshot or bug report says what is running.
- One click on the path above a document, or on the branch name in the status bar, highlights that text, and Ctrl+C copies it. A click elsewhere or Esc clears the highlight.

### Fixed

- A table wider than the Markdown preview now scrolls horizontally inside its own scroll area, with space after the last column, instead of running past the window edge.
- When more tabs are open than fit, the tab strip's scroll bar now sits in its own thin band under the tabs instead of covering their names.

## [1.4.0] - 2026-11-09

### Added

- Markdown documents (`.md`, `.markdown`) open as a rendered preview, and a selected Markdown file in the changes view has a **Preview** button that opens it rendered. **Preview / Source** or Ctrl+Shift+V switches to the raw text. The preview uses a larger, centered reading column, draws body text and headings in Segoe UI on Windows, and follows the font zoom. Images are not loaded, only `http`, `https`, and `mailto` links open, and files over 512 KiB show the source.
- `dff --update` now shows what it is doing: the version and archives being installed, download progress with sizes (one updating line with a progress bar in a terminal, plain lines when output is redirected), and the checksum, install, and refresh steps. The progress goes to stderr, so the final result line stays on stdout.

### Fixed

- Keyboard (Tab) and screen-reader order now reach the repository tabs before the UI −, UI +, Theme, and Help controls, and those controls follow their on-screen order.

## [1.3.1] - 2026-10-27

### Added

- The fastdiff app icon now appears on the window and taskbar, and on `fastdiff-gui.exe` in Windows Explorer.

## [1.3.0] - 2026-10-27

### Added

- Color themes: a **Theme** button (or Ctrl+K then Ctrl+T) offers Default, Dark Modern, One Dark Pro, Dracula, Catppuccin Mocha, and GitHub Light. Each theme sets the window, diff, and syntax colors; hovering a theme previews it and Esc restores the previous one. The menu can follow the system light or dark mode (Windows and macOS) and give the code viewer its own theme. `--color-theme NAME` sets the theme for one window without saving it. Function names and type names are now highlighted in code.
- The theme choice and the UI zoom are remembered between launches in `fastdiff/settings.json` in your config directory.

### Changed

- The launcher and the viewer must come from the same version: an older running viewer rejects launches that carry `--color-theme`.
- Release archives include `licenses/color-themes-NOTICE` with the licenses of the theme colors.

## [1.2.0] - 2026-10-19

### Changed

- The toolbar and tab strip are redesigned. Each tab shows a folder or document icon and, for duplicate names, its parent folder; the active tab is filled and every tab has a dimmed close control. The window-wide UI size, zoom and Help controls sit at the right end of the tab row. The toolbar keeps search and the Full file, Git Diff and Git views, and breaks into two rows below 620 px. A path row always shows the path with the Side by side and Unified toggle and Copy. Branch and path labels are selectable.
- Opening a file directly (`dff <file>`) inside a Git repository shows its content sooner: the file is shown before the repository is watched, which saves about 140 ms on Linux and 230 ms on Windows in a repository with thousands of directories. A file left open in a repository also uses less CPU, because the branch and Git status are no longer refreshed every two seconds while only the file is shown.
- Large text documents use less memory on Linux: memory freed while a document loads is returned to the system, so ten open 8 MB documents take about 16% less memory (about 90 MiB) and each additional open document costs about 34 MiB instead of 45 MiB.

## [1.1.0] - 2026-10-15

### Added

- A macOS (Apple Silicon) build: a `fastdiff-<version>-macos-arm64.tar.gz` release archive that the installer sets up as `dff`. Shortcuts use <kbd>Cmd</kbd> instead of <kbd>Ctrl</kbd> on macOS. The macOS binaries are not signed or notarized.

### Changed

- Unpushed works on a branch without an upstream: it lists the commits that are not on another local or remote-tracking branch, and shows the whole history of a branch that has no other branch to compare with. Previously the view stayed empty with a "no configured upstream" notice. Nothing is fetched, so remote branches deleted on the server but not pruned locally still count as pushed.

### Fixed

- The window chrome, including the native title bar, stays dark when the system appearance is light, instead of a light frame around dark diff panes.
- File names and diff text in Chinese, Japanese, or Korean show the characters instead of empty boxes. A system CJK font is loaded only when such text appears, so other repositories pay no startup cost.

## [1.0.1] - 2026-10-15

### Fixed

- Full File no longer fails with "os error 123" on native Windows repositories.

### Changed

- Selecting a file starts its Git comparisons together instead of one after another, and a file you already viewed is shown immediately from cache while it is re-checked. Speedup has not been measured.

## [1.0.0] - 2026-10-13

First stable release of fastdiff, the read-only Git change viewer, published from this repository.

### Added

- A native Rust window for reviewing Git changes with virtualized rows and cached diffs, opened with the `dff` terminal command (`fastdiff` from manual archives).
- One **All** view listing each path once, with Unpushed, Staged, and Unstaged comparisons labeled separately, plus dedicated `unstaged`, `staged`, and `unpushed` views and untracked files.
- Side-by-side and unified layouts, changed-file tree with filter, hunk and file navigation, in-diff search, and a local reflog panel. <kbd>F1</kbd> lists the keyboard shortcuts.
- Automatic refresh when files change, and summaries instead of freezes for binary files, conflicts, and oversized changes.
- A searchable full-text view for any text file, including files outside Git.
- `--theme` for Material file icons and a colored reflog.
- Native Linux and Windows windows, with a paired helper for repositories that live in WSL.
- An installer that downloads verified release archives, pairs the Windows app with the WSL helper, and supports `dff --update` and `dff --uninstall`.
- A shared agent skill so coding agents can open the viewer for a user.

### Changed

- The product, binaries, and environment variables are named `fastdiff`, `fastdiff-gui`, and `FASTDIFF_*`. Releases before the rename shipped as `diffcode`; the installer removes legacy `diffcode` binaries.

### Migration

- Installations made before the project moved to `luisblanco93/fastdiff` still update from the previous repository. Rerun the installer from [docs/distribution.md](https://github.com/luisblanco93/fastdiff/blob/main/docs/distribution.md#install-fastdiff) once to switch; there is no automatic cross-repository redirect.
- Legacy `DIFFCODE_*` and `DIFFVIEWER_*` environment variables are not read. Rename them to `FASTDIFF_*`.
- Keep the launcher, GUI, and WSL helper from the same release; mismatched builds are rejected.
