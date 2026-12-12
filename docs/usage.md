# Reviewing changes

After [installation](distribution.md#install-fastdiff), run `dff` in the active repository, or pass a repository directory or text file. Manual app archives expose `fastdiff`, which accepts the same launch arguments. File arguments open full text, including clean and ignored files or files outside Git. `--file` selects a repository-relative filename; an unchanged selected file opens as full text. `--view` accepts `all`, `unstaged`, `staged`, or `unpushed`.

Any coding agent can use the same [fastdiff skill](../skills/fastdiff/SKILL.md) to install or launch the viewer through its shell tool.

```bash
dff . --file 'src/a file.rs' --view unstaged
```

Use `dff . --theme` (or `fastdiff . --theme` with a manual archive) to enable Material icons in the directory tree and gold commit IDs (`#BE9A4A`) and green branch names (`#58EA51`) in the Reflog section. Icons apply to every tab in the current window and stay enabled until that window closes; subsequent launches into that window without `--theme` do not turn them off. `--theme` is not saved, so a new window without it uses the default icons. It is unrelated to the color themes below. The icons are bundled locally in the executable; enabling them requires no downloads. Unmatched files keep the generic document icon.

**All** includes unpushed commits, staged changes (HEAD → index), unstaged changes (index → working tree), and nonignored untracked additions. Each destination path appears once, with separate comparisons ordered Unpushed, Staged, then Unstaged/Untracked. **Unpushed** compares the merge base of the configured upstream and HEAD to HEAD, showing the cumulative net change across local commits. It uses locally stored refs and never fetches (only [pull request](#pull-requests) tabs do). Ahead, behind, and diverged branches therefore show only the local side's changes since their common ancestor. Without an upstream commit (none configured, or the configured ref no longer exists), Unpushed compares HEAD with the commit where it leaves every other local and remote-tracking branch, so it lists only commits that are not on another branch. When the current branch is the only local branch and there are no remote-tracking refs, nothing has been pushed: Unpushed then shows the whole history of the branch, and All shows only working changes and points to the Unpushed view. This fallback never fetches, so a remote branch that was deleted on the server but not pruned locally still counts as pushed, and when HEAD merged several diverged branches only one merge base is used. Detached/unborn HEAD, unrelated history, and too many unshared commits receive explanatory states; All still shows working changes.

Use `dff <path>` to open a text file or an image. Relative paths resolve from the terminal's current directory. How fastdiff is opened decides what it shows: a repository shows its changes, and a file shows only that file, also inside a repository. In the changes view, **Source** shows the selected file as it is on disk, without the diff; it is disabled for a deleted file. While the file is shown, no Git view or layout is highlighted: click **Side by side**, **Unified**, a Git view, or a file in the list, or press Ctrl+1–4, to return to the changes. Changing the Git view keeps the repository tree visible, retains the selected file when it matches, and otherwise selects the first changed file. An empty filter shows “No changes in this view.” Deleted files remain available as diffs. Documents have one pane with line numbers, selection/copy, horizontal scrolling, and **Search document** across the entire loaded text, including long lines. Documents do not fold context or permanently truncate line previews.

A document with a `.md` or `.markdown` extension opens as a rendered Markdown preview. **Preview / Source** (Ctrl+Shift+V) switches between the preview and the raw text, per tab and without saving the choice. Search (Ctrl+F, F3, or typing in the search field) returns to Source. The preview uses a larger, centered reading column, uses Segoe UI for body text and headings on Windows, follows the font zoom (Ctrl+- / Ctrl++), follows the active theme, and reloads when the file changes. Images are not loaded, so they show as placeholders with their alt text on hover. `http`, `https`, and `mailto` links open in the browser. A link to a local file, such as `docs/usage.md` or `../README.md`, opens that file in a fastdiff tab, or switches to it if it is already open: it resolves from the folder of the shown file, and a link starting with `/` resolves from the repository root. Links to a `#section`, a folder, a network share, or another scheme are ignored. Files over 512 KiB show Source with a notice. In the changes view, a selected `.md` file offers **Preview**, which opens the working-tree file rendered, beside **Source**, which opens its raw text. The diff itself is unchanged.

Repository-backed tabs show the current branch at the left of the bottom status bar; hover it for the full name. Detached checkouts show **Detached HEAD**. The collapsible **Reflog** panel below the directory tree (Ctrl+5) shows the local HEAD reflog, newest first, including commits, branch switches, resets, and branch renames. Each row has three aligned fields without column headers: the entry’s abbreviated commit SHA, current Git ref decorations in parentheses, and `HEAD@{n}: action`. Decorations are empty when no current ref points at the entry’s commit; they do not identify the branch at the time of the event. With `--theme`, SHAs are gold (`#BE9A4A`) and decorations are green (`#58EA51`). Detached HEAD still shows its reflog; an unborn HEAD or empty reflog shows **No reflog entries**. The panel reads local Git data and never fetches.

Expand or collapse Reflog by clicking its header or pressing Ctrl+5. The directory tree and selected diff stay visible, with separate scrolling for files and reflog entries. Rows are informational and do not open file changes. Search, diff filters, and file navigation remain available while the panel is open. Automatic refresh and F5 update both the current view and the expanded reflog.

Text loading supports UTF-8, UTF-8 BOM, and BOM-marked UTF-16. Binary content, unsupported encodings, read failures, and files exceeding 10 MiB or 100,000 lines produce an error. Git patches have an additional 2 MiB preview limit (see the automatic limits below). Atomic saves reload the requested path; disappearance displays an error in the same tab.

Repository and document tabs occupy a separate scrollable strip above the tools. Each tab shows a folder icon for a repository, a document icon for a file, or a pull request icon for a pull request, never the branch; the active tab is teal, amber, or blue to match; tabs with the same name add as many parent folders as it takes to tell them apart. A filled background and an underline identify the active tab; the close control stays inside its tab and is dimmed until the tab is active or hovered. Newly selected tabs scroll into view. Drag a tab along the strip to reorder it; neighbouring tabs slide aside as it passes them. UI − / UI + (with the current zoom percentage), Theme, and Help stay fixed at the right end of the strip. Select a file from the expandable changed-file tree. Its path stays above the content, next to the Side by side / Unified choice; hover the path to read it in full when space is limited. Click a folder or its arrow to expand or collapse it. Filtering reveals matching files with their parent folders; clearing the filter restores your previous expansion. File navigation reveals the selected file even if its folder was collapsed. The toolbar groups search and the Git views, which only repository tabs have; below about 480 logical pixels it breaks into two rows (search, then Git views). Hover All to see which changes it includes. Empty views suggest switching to All, checking the repository, or refreshing. Right-click the path above the content, or a file in the tree, to copy: the menu offers Copy path and, for the file that is shown, the selected comparison’s patch or source lines, with a comparison selector when several are available (a file row that is not shown offers only Copy path). The copy shortcuts below are unchanged; they describe what source includes. Side by side / Unified switches the diff layout for every tab, and returns to the diff from Source or Preview; Source, and Preview for Markdown, sit beside it; a “Unified · narrow window” note appears when a narrow window switches automatically. UI − / UI + scales the whole interface, including navigation and status text, in steps of 10% from 75% to 200%; Ctrl+- / Ctrl++ independently adjusts source text. Help opens a scrollable shortcut reference and names the selected comparison used for whole-comparison copy commands. Escape closes Help.

Drag to select multiple source lines in either pane. Selection stays in the pane where the drag began, including when crossing the divider. Drag above or below the viewport to scroll, double-click anywhere on a line, including a space or the empty area after the text, to select the entire source line, or Shift-click to extend the selection. Right-click preserves the pane's existing selection and offers Copy selection and Select all. Ctrl+C copies source text with line breaks, excluding gutters, headers, diff markers, and the opposite pane. Ctrl+A selects all available source in the active comparison and pane, including folded context; unified mode follows its displayed source order. Selection survives scrolling and font changes and clears when the document, file, comparison, or layout changes.

Collapsed context can be expanded to inspect nearby unchanged lines. The diff panes fit the available window width and share one aligned vertical scroll position. Each pane scrolls long source lines horizontally with fixed line numbers. In a diff, a line longer than 4,096 bytes shows a preview ending in “… [long line; copy source for full text]”; Copy source returns the full line. Source scrolls through complete lines. Below 640 logical pixels of diff width, side-by-side temporarily becomes unified; at 680 pixels or wider it returns to side-by-side. The explicit unified preference remains active until toggled off.

On macOS, every <kbd>Ctrl</kbd> shortcut below uses <kbd>Cmd</kbd> instead; Help shows the labels for your platform.

| Shortcut | Action |
|---|---|
| Ctrl+F | Focus diff search |
| Ctrl+Alt+F | Focus filename filter |
| F3 / Shift+F3 | Next / previous search match |
| Enter / Shift+Enter in diff search | Next / previous match |
| Ctrl+C / Ctrl+A | Copy selection / select all in active pane |
| F1 / Escape | Open / close Help |
| F5 | Refresh (a pull request tab fetches again) |
| Ctrl+V outside text fields | Open a copied pull request link |
| Alt+Up / Alt+Down | Previous / next file |
| Ctrl+Up / Ctrl+Down | Previous / next hunk |
| Up / Down / Left / Right | Scroll active document / diff pane |
| Ctrl+- / Ctrl++ | Decrease / increase font size |
| Ctrl+1 / Ctrl+2 / Ctrl+3 / Ctrl+4 | All / Unstaged / Staged / Unpushed |
| Ctrl+5 | Expand / collapse Reflog panel |
| Ctrl+Shift+U | Toggle unified layout |
| Ctrl+Shift+V | Toggle Markdown preview (Markdown files; opens Preview from the diff, and previews a Markdown file in a pull request tab) |
| Ctrl+Shift+K | Collapse context |
| Ctrl+Shift+C | Copy file path |
| Ctrl+Alt+C | Copy selected comparison's patch |
| Ctrl+Alt+Shift+C | Copy selected comparison's source |
| Ctrl+Alt+Left / Ctrl+Alt+Right | Previous / next copy comparison |

These are application defaults. Text fields retain normal editing shortcuts. Whole-comparison source copying uses the comparison's new source lines, or its old source lines when no new source is available. These are the lines in the selected comparison (changed lines plus its surrounding context), not necessarily the entire file; open Source to copy a whole file. Long lines are copied in full. Choose the copy comparison with Ctrl+Alt+Left/Right; Help shows its label.

Click or hover over a document / diff pane to scroll it with the arrow keys. Drag the top edge of the expanded Reflog section to adjust its height; collapsing and reopening it preserves that height.

Changes refresh automatically. Native Linux and Windows tabs use filesystem notifications (250 ms debounce) plus two-second freshness checks; WSL tabs have no filesystem notifications and rely on the two-second checks and F5. Inactive tabs pause automatic refresh. Scroll is retained when the same file remains available; source selection clears when the document reloads. A binary, conflict, or loading-limit summary explains why text is unavailable (a changed image shows its pictures instead). The automatic limits are 10 MiB per file, 2 MiB per Git patch preview, and 100,000 rows.

Images: `dff logo.png`, or **Source** on an image in the changes list, shows the picture with a caption of its size in pixels and its file size. The diff of a changed image shows **Before** and **After**, each captioned the same way (for example `Before · 120 × 80 · 3.4 KB`). A new image shows only After and a deleted one only Before. Side by side puts them in two columns; Unified, and a narrow window, stack them. In All, each comparison (Unpushed, Staged, Unstaged) has its own heading and pictures. PNG, JPEG, GIF (first frame), WebP, BMP, and ICO are supported. Pictures shrink to fit and are never enlarged, over a gray checkerboard that shows transparency. Images over 10 MiB or 64 megapixels, damaged images, and Git LFS pointer files show a short message for that side only, and the other side still shows. Editing the image on disk updates the view without F5. Markdown images, SVG, zoom, pixel comparison, animation, and copying the picture are not supported.

Opening another repository adds a tab. Closing the application ends owned helpers. The launcher does not wait for review feedback; returning to the agent conversation needs no approval or message exchange.

## Pull requests

`dff --pr 123` and `dff https://github.com/owner/repo/pull/123` open a GitHub pull request in its own tab. The link may end in `/files`, `/commits`, or `/checks`, or carry a query or fragment. `--pr` uses the remote named `origin`; a link needs a remote of the local clone that points to the same GitHub repository (HTTPS, `git@github.com:`, or `ssh://`), otherwise fastdiff reports an error naming `owner/repo`. Pass a repository directory to choose the clone: `dff ../clone --pr 123`. `--pr` and links cannot be combined with `--file`, `--view`, or `--document`.

The tab lists the files the pull request changes, compared with the merge base of its target branch, and shows each diff like the Unpushed view under a **Pull request** label. It is read-only and has no review comments. A selected Markdown file shows one **Preview** button in the path row: it renders the file as the pull request has it, read from the pull request's head commit and not from your working tree, and pressing it again, Ctrl+Shift+V, **Side by side**, or **Unified** returns to the diff. When the pull request deletes the file, Preview is disabled. Search shows the source of the previewed file, F5 reads the preview again from the refreshed head, and selecting another file opens its diff, so Preview is off again. Links in the preview do nothing. Reflog and Source are left out, and the toolbar shows only search and one selected **PR #123** button with the pull request glyph (it does nothing when clicked); the Git view buttons are left out. The tab shows the same glyph instead of a folder and is named `#123`, with the title when known; hover it for `Pull request #123: title`. The status bar shows the glyph and the source branch instead of the local branch.

A header above the changes has two rows. The first shows the glyph, the number, the state (Open, Draft, Merged, or Closed) in a filled pill like GitHub's (a white glyph and word on green, purple, red, or gray), and then the title. The second says what the pull request does: `octo wants to merge fix into main`, `octo merged fix into main`, or `octo wanted to merge fix into main`, or just `fix into main` when the author is unknown. Without `gh` it says `Compared with main (default branch)` instead. The pill's colors follow GitHub's: green for open, purple for merged, red for closed, and gray for draft.

fastdiff fetches with Git when the tab opens and when you press F5; nothing refreshes in the background, and switching tabs does not fetch. The fetch writes only `refs/fastdiff/pull/<number>/head` and `refs/fastdiff/pull/<number>/base` in the repository. It does not touch your branches, remote-tracking branches, tags, working tree, or `FETCH_HEAD`. To delete these refs:

```bash
git for-each-ref --format='delete %(refname)' refs/fastdiff/ | git update-ref --stdin
```

With the GitHub CLI (`gh`) installed and signed in, fastdiff reads the target branch, title, author, and state from `gh pr view`. Without it the tab is named `#123`, compares against the remote's default branch, and shows a notice: a pull request that targets another branch may then list extra changes. A fetch that fails (offline, no access, no such pull request) opens the tab with an explanatory notice. Git runs without prompts, so credentials must come from a credential helper or an SSH agent, and a fetch or `gh` call that takes longer than 180 seconds is stopped with a notice. Opening a pull request needs Git 2.29 or newer, because the fetch uses `--no-write-fetch-head`. A merged pull request whose commits are already part of its target branch can list no changes.

## Opening a pull request from the app

The **+** after the last tab opens a small box: paste a pull request link, or type a number such as `57` or `#57` (a number means the pull request of `origin`), and press Enter. Esc or a click elsewhere closes it, and a mistyped value shows an error under the field. The pull request opens in a new tab for the repository of the active tab, including its WSL target; the box says which repository it fetches into. A tab with no repository, such as a standalone file, asks you to open a repository first. Opening the same pull request again switches to its tab and fetches it again.

Pasting a pull request link anywhere in the window while no text field has focus opens it the same way. A bare number or other text is ignored.

## Color themes

The **Theme** button (or Ctrl+K then Ctrl+T outside text fields) opens six themes: Default, Dark Modern, One Dark Pro, Dracula, Catppuccin Mocha, and GitHub Light. A theme sets the window chrome, the diff colors, and the syntax colors. Hover or focus a theme to preview it on the whole window; Esc or closing the menu restores the previous theme, and a click saves the choice. Colors follow the official themes, adapted for readability where the original text or comments fell below a 4.5:1 contrast on the diff backgrounds.

- **Follow system theme** switches between a dark and a light theme with the operating system, and you pick one theme for each mode. It is available on Windows and macOS only; on Linux X11 and Wayland the system theme is not reported. Clicking a theme turns following off.
- **Code viewer same as app theme** is on by default. Turn it off to give the code panel (background, diff, and syntax) its own theme.
- `dff . --color-theme dracula` sets the theme for that window until it closes without saving it. Valid names are `fastdiff` (the Default theme), `dark-modern`, `one-dark-pro`, `dracula`, `catppuccin-mocha`, and `github-light`.

The choice and the UI zoom are remembered in `fastdiff/settings.json` in your config directory (`$XDG_CONFIG_HOME` or `~/.config` on Linux, `~/Library/Application Support` on macOS, `%APPDATA%` on Windows). A missing or damaged file falls back to the defaults. Theme colors are credited in `licenses/color-themes-NOTICE` in the release archives.

## Troubleshooting

- **Git unavailable:** standalone document viewing works without Git. For Git review, install Git in the environment that owns the repository and ensure it is on PATH.
- **Pull request will not load:** read the notice in the tab. Check that the clone has a remote for the repository, that Git can fetch from it without a prompt, and press F5 to try again.
- **No changes:** check the selected view and repository path. Unpushed shows net changes against the last fetched upstream ref, or, without an upstream, against other local and remote-tracking branches (the whole branch history when there are none, in the Unpushed view only); ignored files are excluded from Git review but can be opened as documents.
- **Not a Git repository:** pass a directory inside an initialized Git repository. For a repository target, the launcher validates Git before opening or forwarding the request and prints a discovery error in the terminal. When the launcher returns, the app has accepted the request; the requested diff may still be loading.
- **No Linux display:** launch from a graphical session or use the native Windows bridge under WSL.
- **Prefer the Linux window in WSL:** launch with `dff . --native` from a graphical Linux/WSLg session.
- **WSL launch failure:** follow the [installation troubleshooting](distribution.md#troubleshooting). Managed setup installs the matching helper and Windows app; manual archives use the helper steps in that guide.
- **Helper mismatch/disconnect:** install GUI and helper from the same build and launch again. An incompatible helper cannot safely serve the GUI.
