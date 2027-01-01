<p align="center">
  <img src="design/icon.svg" width="112" alt="Arbor's icon">
</p>

<h1 align="center">Arbor</h1>

<p align="center">
  A friendly, fast Git client for <b>Linux, macOS, Windows and FreeBSD</b>.<br>
  Drag-and-drop merging, line-by-line staging, a real conflict wizard, and an undo button that covers almost everything.
</p>

<p align="center">
  <a href="https://github.com/bmickov/Arbor/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/bmickov/Arbor?label=release"></a>
  <a href="https://github.com/bmickov/Arbor/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/bmickov/Arbor/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows%20%7C%20FreeBSD-informational">
  <a href="LICENSE"><img alt="License: GPL-3.0-or-later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue"></a>
</p>

<p align="center">
  <a href="https://github.com/bmickov/Arbor/releases/latest"><b>Download</b></a> ·
  <a href="#a-quick-tour">Tour</a> ·
  <a href="#features">Features</a> ·
  <a href="#keyboard">Keyboard</a> ·
  <a href="#build-from-source">Build from source</a>
</p>

![Arbor's history view: a commit graph of several branches, with the selected commit's changes beside it](docs/screenshots/history.png)

Arbor is an original app, free and open source under the GPL. It's inspired by
the workflows that make Tower pleasant, but isn't affiliated with Tower or
fournova and contains none of their code or artwork.

## Why Arbor

- **Stage exactly what you mean.** Whole files, single hunks or individual
  lines: click, shift-click or drag across a diff, then stage or discard.
- **Undo almost anything.** Commits, merges, rebases, resets, discards (even of
  new files), branch and stash operations: Ctrl+Z puts them back, and
  Ctrl+Shift+Z does them again.
- **Drag and drop.** Drop a branch on another to merge or rebase, on a remote to
  push; drag commits to reorder them or onto your branch to cherry-pick.
- **Conflicts without fear.** Each conflict side by side, mine against theirs,
  with one click per side. Arbor tells you a merge will conflict *before* you start.
- **Your own git and ssh.** On Linux, macOS and the BSDs, Arbor fetches and
  pushes with the git you have, so your SSH config, keys, credential helpers,
  hooks and Git LFS work as they do in a terminal.
- **Fast on big repositories.** History, blame and file lists load a page at a
  time, and diffs with millions of lines still scroll smoothly.
- **Everywhere you work.** Native installers for Windows, macOS (Apple silicon
  and Intel), Linux (.deb, .rpm, AppImage, x64 and arm64) and FreeBSD.

## A quick tour

### Stage lines, not just files

Select the lines you want in any diff and stage or discard just those. The
commit composer remembers your draft, knows your templates, and shows who
you're committing as.

![The Changes view: a file's diff with four added lines selected and a bar offering to stage or discard them](docs/screenshots/changes.png)

### Resolve conflicts side by side

Every conflict in a file, your version beside theirs (and the common base when
you want it). Pick a side, take both in either order, or write the result
yourself, then mark the file resolved and commit the merge.

![The conflict wizard with two conflicts in a TypeScript file, Mine and Theirs side by side: one is resolved, with its result below](docs/screenshots/conflicts.png)

### All your repositories at a glance

Group your repositories, see which ones have changes, commits to push or pull,
stashes or a merge in progress, and fetch them all at once.

![The repository list, grouped into Work and Personal, with branch, sync, changes and last commit columns](docs/screenshots/repositories.png)

### Tidy up branches

Branches Review lists every local branch with whether it's merged (including
squash and rebase merges), how far it's ahead and behind, and whether its
remote branch still exists. Archive or delete the ones you're done with, all at
once; one Undo brings them back.

![Branches Review with six branches, the two merged ones selected to archive or delete](docs/screenshots/branches-review.png)

### Do anything from the keyboard

Quick Actions (Ctrl+Shift+P or Ctrl+K) searches commands, branches, tags,
commits, files and repositories in one box. Every command's shortcut can be
changed.

![Quick Actions listing the commands and commits that match “merge”](docs/screenshots/quick-actions.png)

### Make it yours

Light and dark themes (or follow your desktop), Ubuntu's own look in light and
dark, Dracula, and adjustable fonts and sizes for the interface and for code.

<p align="center">
  <img src="docs/screenshots/themes.png" width="640" alt="The Appearance preferences with the System, Arbor Light, Arbor Dark, Ubuntu Light, Ubuntu Dark and Dracula themes">
</p>

## Download

Get the latest version from the [**Releases page**](https://github.com/bmickov/Arbor/releases/latest):

| System | File |
| --- | --- |
| **Windows** 10 and 11 (x64) | `Arbor_<version>_x64-setup.exe` (or the `.msi`) |
| **macOS** 13 or newer, Apple silicon and Intel | `Arbor_<version>_universal.dmg` |
| **Debian** 12+, **Ubuntu** 22.04+, and distributions based on them (Mint, Pop!_OS) | `Arbor_<version>_amd64.deb` / `_arm64.deb` |
| **Fedora**, **openSUSE**, **RHEL** 10 with EPEL | `Arbor-<version>-1.x86_64.rpm` / `.aarch64.rpm` |
| **Other Linux** with glibc 2.35 (2022) or newer | `Arbor_<version>_amd64.AppImage` / `_aarch64.AppImage` |
| **FreeBSD** 14+ (x64) | `Arbor_<version>_freebsd_amd64.tar.gz` |

```sh
# Debian, Ubuntu
sudo apt install ./Arbor_*.deb

# Fedora, RHEL
sudo dnf install ./Arbor-*.rpm

# openSUSE
sudo zypper install --allow-unsigned-rpm ./Arbor-*.rpm

# AppImage
chmod +x Arbor_*.AppImage && ./Arbor_*.AppImage

# FreeBSD
doas pkg install webkit2-gtk_41 git
tar xzf Arbor_*_freebsd_amd64.tar.gz && cd arbor-* && doas ./install.sh
```

Arbor isn't in the Snap Store yet: its snap uses classic confinement (no
sandbox, so it can open any folder and use your own git, ssh and editor), and
the store has to review that first. To build the snap yourself, see
[docs/snap.md](docs/snap.md).

The AppImage adds Arbor to your applications menu the first time it runs
(a launcher in `~/.local/share/applications` and icons in
`~/.local/share/icons`), so the dock and task switcher show its name and
icon. It follows the AppImage if you move it or switch versions; turn it off
in Preferences → General to remove it. The .deb and .rpm install their own.

The builds aren't signed with a paid certificate, so the first launch asks
you to confirm: on **macOS**, open System Settings → Privacy & Security and
choose *Open Anyway*; on **Windows**, choose *More info → Run anyway*. Each
release lists SHA-256 checksums in `SHA256SUMS.txt`.

Want the very latest? Every push to `main` that changes more than
documentation is built for every platform by
[GitHub Actions](https://github.com/bmickov/Arbor/actions/workflows/ci.yml):
open a run and download the installers under *Artifacts* (you need to be
signed in to GitHub).

### Updates

Arbor checks GitHub for a new release when it starts and once a day after
(turn that off in Preferences → Updates, which also shows your version and
has a **Check for updates** button). When there's one, it says so; nothing
is downloaded until you choose **Install and restart**. Every download is
checked against the release's `SHA256SUMS.txt` before it's used, then:

| Installed from | How it updates |
| --- | --- |
| AppImage | The new AppImage replaces the old file, and Arbor restarts |
| .deb / .rpm | The package is installed with apt, dnf, zypper or rpm (asks for your password), and Arbor restarts |
| macOS .dmg | The new app replaces the one in Applications, and Arbor restarts |
| Windows .exe / .msi | The installer of the same kind runs and opens Arbor again |
| Snap Store | The Snap Store updates it; Preferences → Updates says so instead of checking GitHub |
| FreeBSD, a build from source | The release page opens, to download it yourself |

The check asks `github.com` where the latest release's checksum file is,
which names the version; release notes come from GitHub's API when it's
reachable. GitHub sees your Arbor version and, like any website, your IP
address; nothing about your repositories is sent.

### From the terminal

The .deb, .rpm and FreeBSD packages install an `arbor` command. `arbor .`
opens the repository you're in, and you can go straight to what you want to
see:

```sh
arbor changes                  # what you've changed, and the commit message
arbor history main             # a branch, a commit, or every version of a file
arbor blame src/app.ts         # who last changed each line
arbor compare feature/login    # what a branch has that yours doesn't
arbor stashes                  # changes you've put aside
arbor branches                 # which branches are merged, stale or gone
arbor reflog                   # where HEAD has been, to recover lost commits
```

If Arbor is already open, it opens there, in a tab. `-C <folder>` works in
another folder, as with git, and `arbor --help` lists everything. Without an
argument, Arbor picks up where you left off (unless that's turned off).

The other downloads have the command too, under a longer name:

- **AppImage:** the AppImage itself, as in
  `~/Applications/Arbor_<version>_amd64.AppImage history`.
- **macOS:** `/Applications/Arbor.app/Contents/MacOS/arbor`, which an alias in
  your shell's settings can shorten.
- **Windows:** `%LOCALAPPDATA%\Arbor\arbor.exe`, or
  `C:\Program Files\Arbor\arbor.exe` from the `.msi`. It opens a window of its
  own each time.

### Where Arbor keeps things

| System | Repository list | Preferences and open tabs |
| --- | --- | --- |
| Linux, BSDs | `~/.config/arbor` | `~/.local/share/app.arbor.git` |
| macOS | `~/Library/Application Support/arbor` | `~/Library/WebKit/app.arbor.git` |
| Windows | `%APPDATA%\arbor` | `%LOCALAPPDATA%\app.arbor.git` |

A repository's undo history is in its own `.git/arbor` folder.

## Features

Click a group to expand it.

<details>
<summary><b>Quick Actions</b></summary>

- Ctrl+Shift+P (or Ctrl+K) opens one search box for everything: run any
  command, check out a branch, jump to a tag or commit (by message, author or
  ID), open a file's history, or switch repository
- Say what to do with which branch: `merge radar`, `rebase onto main`,
  `squash`, `compare`, `checkout`, `push`, `rename`, `delete`. Or choose the
  command first (Ctrl+Shift+M to merge) and the branch next
- It opens with the commands you ran last

</details>

<details>
<summary><b>Many repositories</b></summary>

- A repository manager (Ctrl+T) lists every repository you've added, with its
  branch, commits to push and pull, uncommitted changes, stashes and latest commit
- Organise repositories into groups by dragging them; rename or reorder groups
- "Find repositories in a folder" scans something like `~/code` and adds
  everything inside it in one go, optionally as a group
- Fetch all repositories (or one group) at once; right-click selected
  repositories or a group to pull or push them all too, four at a time.
  A repository where that failed gets a warning sign until it works again
  (hover for why), and **Details** on the message lists every failure in
  full. Network trouble is said plainly ("Couldn't find the server…"), and a
  repository something else is fetching at the same moment (the background
  fetch, an editor) waits its turn instead of failing on git's lock files
- **Work in several repositories at once**: start a push in one tab, switch
  to another and fetch or pull there while it runs. Each tab shows a spinner
  while its repository is busy, and messages from a background tab say
  which repository they're about
- The list is a table that fills the window: repository, branch, commits to
  push and pull, changes and stashes, the last commit's message and when it
  was made. Drag the edges in the header to resize columns (double-click to
  fit them again); the commit message takes whatever room is left
- Keyboard: arrow keys move through the list (Shift extends the selection),
  Enter opens, Space selects, Ctrl+A selects all, Delete removes from the list
  after asking. Select with Ctrl+click or Shift+click; a bar at the bottom
  opens or removes the selection
- Open repositories in tabs; each tab keeps its own view, selection and history
  position
- Folders that moved or were deleted are flagged, with Locate… and Remove

</details>

<details>
<summary><b>Resizable panels</b></summary>

- Drag any divider: the sidebar, file lists, the commit composer, the stash,
  reflog, compare and file-browser lists, the split between a commit's
  details and its diff, and the columns of the repository list. Double-click
  a divider to reset it; sizes are saved
- Fits small windows (down to 900×560) and large ones: the sidebar, the
  history's columns and the diff's buttons adapt to the room they have

</details>

<details>
<summary><b>Pick up where you left off</b></summary>

- When you quit and start Arbor again, it reopens your tabs on the same tab,
  and each one comes back on the same view (also a comparison, a file's
  history or the file browser), with the same selected commit, file or stash,
  history search, filters and scroll position
- The sidebar width and hidden state, the history split, expanded sidebar
  sections, and the window's size, position and maximised state come back too
- On by default; turn it off in Preferences → General to start on the
  repository list every time

</details>

<details>
<summary><b>Working copy</b></summary>

- Stage, unstage or discard whole files, single hunks, or individual lines
  (click a line, shift-click or drag to extend, ctrl-click to toggle)
- Drag files between the Unstaged and Staged lists
- What you save in an editor or do in a terminal shows up by itself, within
  seconds
- Commit composer with amend, skip-hooks, and a per-repo saved draft
- **Commit and push** in one go: the ▾ beside Commit, or Ctrl+Shift+Enter.
  Amending a commit you already pushed asks first, then force pushes it
- **Co-authors**, as on GitHub: the people button above the message adds
  someone who committed here recently (or anyone) as a `Co-authored-by` line
- **Recent messages**: the clock button above the message brings back one
  of the last messages you committed in this repository (after an Undo, say)
- Double-click a file to stage or unstage it, or press Space, which goes on
  to the next one. Ctrl+F filters the files
- **Suggestions while you type** the message: the names of the files you've
  changed, and a [gitmoji](https://gitmoji.dev) after `:`
- **Messages written by AI**, if you want them: choose a coding agent you have
  installed (Claude Code, Codex, GitHub Copilot CLI or OpenCode) or any
  command, such as a local model with Ollama, in Preferences → Commits. A
  button above the message then has it written from what's staged, in the
  style of your latest commits, as Conventional Commits, with a gitmoji, or as
  one line; or has what you wrote put better. Off until you turn it on, and it
  only runs when you click
- **Fixups**: right-click a commit → "Commit staged changes as its fixup".
  History then offers to fold the fixups into their commits
- Right-click a line of a diff to copy it, or to open the file there in your
  editor (chosen in Preferences → Diffs & Git)
- **Commit templates**: saved message templates (Preferences → Commits), plus
  the repository's own `commit.template`, from the Template menu
- **Author profiles**: see who you're committing as, and switch per repository
  (for example work and personal) from the name above the message
- Ignore a file, all files of its type, or its folder; stop tracking a file
  while keeping it on disk
- **Patches**: save uncommitted changes or any commit as a `.patch` file
  (commits in `git format-patch` format), and apply patch files. Applying an
  emailed patch puts its message in the commit box
- **Partial stash**: right-click files and "Stash … (only these)" puts just
  those changes aside; everything else stays as it is. Stashes can be named
  and include new files, and apply even while other changes are staged
- Runs your **hooks** where git does: `pre-commit`, `prepare-commit-msg`,
  `commit-msg` and `post-commit`, `pre-push`, `post-checkout` and
  `post-merge` (respects `core.hooksPath`). When one stops a commit or a push,
  you see what it printed, and can go ahead without it
- **Conflict wizard**: every conflict in a file side by side, mine against
  theirs (and the common base). Click a side to use it, take both in either
  order, or write the result yourself, then save and mark the file resolved.
  Works with half-edited files, and "Start over" merges the file afresh. Files
  deleted on one side, or binary, get a keep-mine or keep-theirs choice.
  Marking a file resolved (or Stage all) while it still has conflict markers
  asks first, so the markers don't end up in a commit
- **Signed commits** with GPG or SSH keys (Preferences → Commits, for one
  repository or all), using Git's own settings, so the command line agrees.
  Each commit can opt out. Merges, cherry-picks, reverts and rewritten commits
  are signed too

</details>

<details>
<summary><b>History</b></summary>

- Commit graph for all branches, the current branch, or any single branch.
  A branch keeps its colour, and the one you're on is always the first
- **Back and forward** through where you've been, as in a browser: the arrows
  in the toolbar (right-click one for the list), Alt+Left and Alt+Right, or a
  mouse's side buttons
- Commits you haven't pushed (↑) or pulled (↓) yet are marked
- **Contained in**: which branches and tags have a commit
- Commit details with per-file diffs, unified or side by side, and image previews
- **Changed words** are highlighted inside changed lines, so a one-character
  edit in a long line is easy to spot
- **Find in a diff or a file**: click in it and press Ctrl+F, or Ctrl+Alt+F (or
  the magnifier above it) from anywhere; Enter and F3 go through the matches.
  In blame and the file browser too, and in diffs of any size
- **Image diffs**: side by side, a swipe slider, onion skin (fade between
  them) or the pixel difference, with the image sizes
- Changed files as a **folder tree** or a flat list (the folder button above
  the list), in the working copy and in commit details; stage a whole folder
- **Issue links**: issue keys in commit messages (like `ENR-194`) link to
  your tracker; set the pattern in Preferences → Commits (Jira and Linear
  presets). `#123` links to the issue automatically for GitHub, GitLab and
  Codeberg remotes
- **Syntax highlighting** in diffs, the file browser and the conflict wizard,
  for more than 30 languages (turn it off in Preferences → Diffs & Git)
- Signature checks: signed commits show **Verified** when the key is trusted
  (your GPG keyring, or `gpg.ssh.allowedSignersFile` for SSH), **Signed** when
  it can't be confirmed, and **Bad signature** when it doesn't match
- Diffs of any size: a file with hundreds of thousands or millions of changed
  lines opens in a second or two and scrolls smoothly, and you can still stage
  single lines deep inside it. (In very large side-by-side diffs, long lines
  are cut off instead of wrapped; switch to unified to scroll sideways.)
- Diffs with more than 10,000 changed lines (often generated or lock files)
  show a summary and a **Show diff** button instead of loading right away.
  The limit is in Preferences → Diffs & Git, including "Always show"
- File history (follows renames), and **blame**: who last changed each line,
  and when; "Blame before this change" goes back through time, one change at
  a time
- Restore any file to how it was in a commit, or just before it
- **One file's changes**: right-click a file in a commit to apply just its
  changes to your working copy, or undo them there, keeping your other
  edits to it; in a stash, apply just that file
- **Select several commits** (Ctrl+click, Shift+click, Shift+arrows):
  cherry-pick or revert them all as one operation (it pauses on conflicts like
  a rebase, and one Undo takes it back), squash neighbours into one with a
  message you edit, remove them, or copy their IDs. A run of consecutive
  commits shows everything they changed together; two commits anywhere show
  what changed from one to the other
- **Diff options** (the sliders button beside a diff): show the entire file,
  ignore whitespace, show spaces and tabs, side by side, and how many lines
  around each change. Characters that hide in code (zero-width spaces, those
  that turn text around) are always shown
- **Browse files** at any commit, branch or tag: a folder tree with a fast file
  viewer (even for huge files), and **Export as ZIP**
- **Find in files**: search every file's contents at that commit, branch or
  tag (plain text or a regular expression, optionally case-sensitive); click a
  match to open the file at that line
- **Compare branches**: the commits each side has that the other doesn't, and
  every file the branch would change, with one-click merge. It also tells you
  whether merging would conflict, and in which files, before you try
- **Reflog**: everywhere HEAD or a branch pointed recently. Commits that are on
  no branch any more (after a reset, rebase or deleted branch) are marked
  *lost*; **Recover as new branch** brings them back
- **Rebase, cherry-pick and revert pause on conflicts** instead of giving up:
  resolve them in the conflict wizard, then **Continue**, **Skip commit** or
  **Abort** from the banner (a rebase shows which commit it's on, "2 of 5").
  The branch only moves when the rebase finishes, and one Undo reverts it all
- **History filters** (the Filters button): author, a time range, a file or
  folder, and "changes containing" some text (like `git log -S`). They search
  the whole history, not just the loaded commits
- Right-click a commit to check out, branch, tag, cherry-pick, revert, reset,
  edit its message, squash or fixup into its parent, or remove it
- **Fold staged changes into an earlier commit**: right-click any commit on
  your branch → "Fold staged changes into this commit…". The commits after it
  are replayed on top, and your unstaged changes and new files aren't touched
- **Drag a commit up or down to reorder it**
- "Rewrite from here…" opens an interactive rebase editor: reorder by drag,
  then keep, edit message, squash, fixup or remove each commit

</details>

<details>
<summary><b>Branches and remotes</b></summary>

- Select several branches with Ctrl+click or Shift+click and delete them at
  once. One confirmation lists them, flags any with unmerged commits (with a
  "Delete only merged" choice), and one Undo brings them all back
- **Branch folders**: branches named with slashes (`feature/login`,
  `feature/signup`) are grouped in folders in the sidebar, local and remote.
  Folders remember whether they're open; right-click one to expand or collapse
  them all, or to select its branches (to delete them, say). Filtering shows
  the plain list
- **Archive branches you're done with**: the sidebar marks the ones that are
  merged (squash and rebase merges too), stale, or gone from the remote, and
  "Archive" on a branch moves it to an Archived section, out of the way.
  Nothing is deleted: check it out, merge it or bring it back from there.
  "Archive merged and stale branches…" (right-click Branches, or Quick
  Actions) lists them to choose from, and Preferences → General can have it
  done automatically
- **Squash merge**: "Squash merge into …" on a branch (or when you drop one
  on another, or in Compare) stages all of its changes as one change, with a
  message listing its commits, for you to commit. Abort or Undo puts things back
- "Copy name" on branches, remote branches and tags
- **Drag a branch onto another branch** to merge, squash merge or rebase
- **Drag a branch onto a remote** to push it there
- Drag a commit onto the current branch to cherry-pick it
- **Conflict prediction**: merging or rebasing a branch that would conflict
  says so first, listing the files, so you can cancel or go ahead
- Fetch, pull (merge or rebase) and push, with progress and a way to **stop**.
  A rejected push of the current branch offers to pull, then push again
- Every fetch prunes, including the one a pull does and the background one:
  branches deleted on the remote are marked "gone", and Arbor says so, with a
  link to Branches Review
- **Check out remote branches** from the branch menu in the toolbar, the
  branch switcher (Ctrl+P) or the sidebar; if a local branch already has
  that name and tracks something else, Arbor asks for another name instead
  of switching to the wrong branch
- **Pull from any branch**: the Pull dialog (the ▾ beside Pull, or
  Ctrl+Shift+L) pulls any remote branch into the current one, merging or,
  with "Rebase instead of merging" ticked (remembered for next time),
  rebasing; it shows how many commits it brings in, can stash your uncommitted
  changes and put them back afterwards, and can make it the branch's
  upstream. Right-click a remote branch (or drag it onto the current one)
  for "Pull origin/x into main", with or without rebase. Pulling a branch
  that tracks nothing opens the dialog
- **Push anywhere**: the ▾ beside Push pushes the current branch to one of
  another name or on another remote (tracking it from then on, if you like),
  force pushes, or pushes all your tags
- **Sync**: pull, then push, in one click
- **Check out a pull request** by its number or link (Quick Actions), from
  GitHub, GitLab, Codeberg, Gitea or Forgejo
- **Pull requests**: "Create pull request…" on any branch opens the page that
  starts one on GitHub, GitLab (merge requests), Bitbucket, Codeberg, Gitea,
  Forgejo or Azure DevOps, aimed at main (or the branch it's stacked on),
  pushing it first if needed. Publishing a new branch offers it too
- **Open on GitHub** (or GitLab, Bitbucket…): the repository, a branch, a
  commit, or a file as it was in a commit; the repository menu also links to
  its pull requests
- Remotes with a separate push URL (`remote.<name>.pushurl`) push there
- **Fetch automatically** in the background (every 10 minutes by default), so
  the counts of commits to pull stay current
- **What's new**: every fetch (yours or the background one, in any open
  repository) says what came in on *any* remote branch, not just the one
  checked out: "3 new commits on origin/feature and new branch
  origin/fix-login", with Pull (when it's your branch), Show, or Open. In the
  background it's a desktop notification (turn it off in Preferences →
  Diffs & Git); Fetch all in the repository list names the repositories
  with something new
- Large repositories stay quick: the sidebar lists hundreds of remote
  branches or tags a page at a time, and a commit many branches point at
  shows a few labels and "+N" (click for the rest)
- **Safe force push**: force pushes check the remote first, like
  `--force-with-lease`, and refuse if someone pushed since your last fetch
- **Your own git and ssh do the talking** (on Linux, the BSDs and macOS):
  `~/.ssh/config` with its host names, keys and jump hosts, ssh-agent,
  security keys, credential helpers, proxies and Git LFS all work as they do
  in your terminal. What they'd ask there (a key's passphrase, whether to
  trust a new server, a user name and token) Arbor asks in its window
- Clone (with submodules), init, add and remove remotes, track upstream
  branches, push tags and delete them here or on the remote
- **Repository settings** (the repository menu): rename remotes and change
  their fetch and push URLs, edit `.gitignore` (with common patterns for
  macOS, Windows, editors, Node, Rust, Python and PHP), and see every git
  setting that applies, where it comes from, and change this repository's own

</details>

<details>
<summary><b>Git-flow, stacked branches and bisect</b></summary>

- **Git-flow** (toolbar button): set it up once, then start and finish
  features, releases and hotfixes. Finishing merges with a merge commit,
  tags releases and hotfixes on the production branch and merges them back
  into develop, and deletes the branch. If a merge conflicts, resolve and
  commit it, then finish again: it carries on where it stopped. Uses
  git-flow's own settings, so the git-flow command line agrees
- **Stacked branches**: mark a branch as built on another (in the New branch
  dialog, or "Stack on another branch…" in its menu). It's shown under its
  parent, with a **restack** badge when the parent has new commits; restack
  replays just its own commits on the parent, even after the parent was
  rewritten. "Restack … and branches on it" does a whole stack
- **Bisect**: right-click a commit that works → "Find the bad commit after
  this…". Arbor checks out commits in between; mark each **Good**, **Bad** or
  **Skip** until it names the first bad commit. Uses git's own bisect state

</details>

<details>
<summary><b>External tools, pinned branches and Git LFS</b></summary>

- **External diff and merge tools**: Meld, Visual Studio Code, Beyond
  Compare, KDiff3, P4Merge, Kaleidoscope, WinMerge or Kompare, git's own
  difftool/mergetool settings, or any command (`$LOCAL $REMOTE $BASE
  $MERGED`). "Open in diff tool" on any changed file or commit file; "Open
  in merge tool" on a conflict, then mark it resolved when the tool closes
- **Pinned branches**: "Pin to top" on any local or remote branch keeps it
  in a Pinned section at the top of the sidebar
- **Git LFS**: files tracked with LFS are staged as LFS pointers (through
  git), and get their real contents back after every checkout, pull, merge,
  rebase or stash. The sidebar lists tracked patterns, how many files still
  need downloading, and file locks (lock and unlock from a file's menu).
  "Track *.ext with LFS" on any file. Needs git-lfs installed
- **Filters and encodings**: files that go through a filter (git-crypt,
  nbstripout) or have a `working-tree-encoding` are staged and written by
  git, so they're stored as git would store them
- **Sparse checkouts and partial clones**: folders left out stay left out, and
  files that haven't been downloaded yet are when you look at them

</details>

<details>
<summary><b>Worktrees and submodules</b></summary>

- **Worktrees**: check out a branch in its own folder ("Check out in a new
  worktree…" on any branch, or New worktree in Quick Actions), so you can work
  on two branches at once. The sidebar lists them with uncommitted changes;
  click one to open it in a tab. Remove deletes the folder and keeps the branch;
  worktrees whose folder disappeared can be pruned
- **Submodules**: listed in the sidebar with their state (not cloned, at a
  different commit than recorded, or changed). Click to open one in a tab, or
  to clone it; Update checks out the recorded commits, recursively

</details>

<details>
<summary><b>Branches Review</b></summary>

- Every local branch in one table: merged into a base branch or not
  (including squash and rebase merges, which plain Git can't tell), commits
  ahead and behind, upstream status (flags branches whose remote branch was
  deleted), and when it was last touched
- Filter by merged, not merged, stale (30 days to a year), upstream gone or
  archived, select, and archive or delete in bulk; one Undo restores them

</details>

<details>
<summary><b>Stashes</b></summary>

- Stash with a message, optionally including new files or keeping staged changes
- Apply, apply-and-remove, delete, or turn a stash into a branch
- **Snapshots** (the ▾ beside Stash, or Quick Actions): save every
  current change, new files included, as a stash while your working copy
  stays exactly as it is. "Go back to this point…" on any stash makes the
  working copy what it holds, saving where you are now as a snapshot first
- Select several stashes (Ctrl+click, Shift+click, Ctrl+A) and delete them
  together with the Delete key or the Delete button. Deleting always asks
  first, and one Undo restores them all
- Drag a stash onto Changes to apply it

</details>

<details>
<summary><b>Undo</b></summary>

- Ctrl+Z undoes commits, amends, staging, discards (even of untracked files),
  merges, rebases, history rewrites, cherry-picks, reverts, resets, checkouts,
  branch and tag creation, deletion and renames, stash operations, and remote changes
- Undoing a hard reset brings back the uncommitted changes it threw away, too
- **Redo** with Ctrl+Shift+Z (or Ctrl+Y) does again what you undid, one step at a
  time, until you do something else
- **Undo history**: the ▾ beside Undo (or right-click it) to see recent
  operations and undo back to any of them in one go
- The last 100 operations are kept in `.git/arbor/undo.json`, so they can
  still be undone after a restart
- Undo refuses rather than guesses when the repository changed since the
  operation, or when files have been edited since that it would overwrite

</details>

<details>
<summary><b>Safety</b></summary>

- Merges, rebases and rewrites refuse to start over uncommitted changes, and
  offer to stash them, run the operation, and put them back
- Rebases are replayed in memory, and the branch only moves when they finish:
  abort a paused rebase and everything is as it was
- Rewriting commits that are already pushed asks for confirmation first

</details>

## Preferences

Open with **Ctrl+,** or the sliders button.

- **General:** pick up where you left off (on by default); mark merged and
  stale branches in the sidebar (on by default), archive them automatically,
  and how many days without a commit make a branch stale (30 to 365, 90 by
  default); on Linux and the BSDs, add Arbor to the applications menu (on by
  default, for AppImages)
- **Theme:** System (follows your desktop), Arbor Light, Arbor Dark,
  **Ubuntu Light** and **Ubuntu Dark**, which match Ubuntu's Yaru styles with
  Ubuntu orange accents, or **Dracula**
- **Zoom:** 67–200%, as in a browser: everything gets bigger or smaller
  together. Also with Ctrl+= and Ctrl+- (which show the level) and Ctrl+0.
  Tooltips and drop-down lists are Arbor's own, so they follow the theme
  and the zoom like everything else
- **Interface text:** Atkinson Hyperlegible or your system font, 10–20 px
- **Code and diffs:** Commit Mono or your system monospace font, 9–22 px.
  By default code scales along with the interface text, keeping the size
  difference you set; turn off "Scale with interface text" to keep it fixed.
  History rows and the graph scale with the interface text size
- **Diffs & Git:** context lines (or the entire file), when to ask before
  showing large diffs, syntax highlighting, changed-word highlighting, ignore
  whitespace, show spaces and tabs, side-by-side history diffs, your editor,
  external diff and merge tools, how often to fetch automatically, whether to
  tell you about new commits, pull with rebase, stash local changes to pull
- **Commits:** commit templates, messages written by AI, author profiles,
  issue-tracker links, and commit signing
- **Keyboard:** the shortcut of every command, also of those that don't have
  one yet. Click it and press new keys; if another command used them, it loses
  them and you're told which. (Alt+1 … Alt+9, the arrow keys, Space and Esc
  are fixed)
- **Updates:** your version and how it was installed, **Check for updates**,
  the new version's release notes, **Install and restart** or **Skip this
  version**, and whether to check automatically (on by default)

## Keyboard

<details>
<summary>All keyboard shortcuts</summary>

On macOS, Ctrl in the table below is ⌘ (Command), Alt is ⌥ and Shift is ⇧.

| Keys | Action |
| --- | --- |
| Ctrl+Shift+P, Ctrl+K | Quick Actions: search commands, branches, commits, files… |
| Ctrl+Q | Quit (saves your tabs and window first) |
| F11 | Full screen |
| Ctrl+, | Preferences |
| Ctrl+/, F1 | Show keyboard shortcuts |
| Ctrl+T | Show all repositories |
| Ctrl+O | Open a repository |
| Ctrl+Shift+O | Clone a repository |
| Ctrl+Shift+E | Show the repository in your file manager |
| Ctrl+Alt+E | Open the repository in your editor |
| Ctrl+Shift+` | Open a terminal in the repository |
| Ctrl+W | Close tab |
| Ctrl+Shift+T | Reopen the last closed tab, as it was |
| Ctrl+Tab, Ctrl+PageDown / Ctrl+Shift+Tab, Ctrl+PageUp | Next / previous tab |
| Ctrl+Shift+PageUp / Ctrl+Shift+PageDown | Move the tab left / right |
| Alt+1 … Alt+9 | Go to tab 1–8, or the last tab |
| Alt+Left, Ctrl+[ / Alt+Right, Ctrl+] | Back / forward, through where you've been |
| Ctrl+1 / 2 / 3 | Changes / History / Stashes |
| Ctrl+4 / 5 | Branches Review / Reflog |
| Ctrl+P | Switch branch (type to filter, or to create a new one) |
| Ctrl+B | New branch |
| Ctrl+Shift+M | Merge a branch into the current one |
| Ctrl+F | Search history (in Changes: filter the files; on the repository list: filter it; in a diff or file you clicked: find in it) |
| Ctrl+Alt+F | Find in the diff or file on screen |
| F3 / Shift+F3 | Next / previous match |
| Ctrl+Shift+C | Copy the selected commit's ID |
| Ctrl+Enter | Commit |
| Ctrl+Shift+Enter | Commit and push |
| Ctrl+M | Write commit message |
| Ctrl+Shift+A / Ctrl+Shift+U | Stage all / unstage all |
| Ctrl+Shift+S / Ctrl+Alt+S | Stash / apply and remove the latest stash |
| Ctrl+Shift+F | Fetch (on the repository list: fetch all) |
| Ctrl+Shift+↓ / Ctrl+Shift+↑ | Pull / push |
| Ctrl+Shift+L | Pull from another branch… |
| Ctrl+Shift+Y | Sync (pull, then push) |
| Ctrl+Z | Undo the last operation |
| Ctrl+Shift+Z, Ctrl+Y | Redo what was undone |
| Ctrl+R, F5 | Refresh |
| Ctrl+= / Ctrl+- / Ctrl+0 | Zoom in / zoom out / actual size |
| Ctrl+Alt+= / Ctrl+Alt+- | Larger / smaller code text |
| Ctrl+Shift+D | Side-by-side diffs in history |
| Ctrl+\\ | Show or hide the sidebar |

</details>

## Build from source

You need [Rust](https://rustup.rs) 1.90 or newer, [Node.js](https://nodejs.org)
22.18 or newer, Git, and the system libraries Tauri uses:

| System | Install first |
| --- | --- |
| Debian/Ubuntu | `sudo apt install build-essential file libssl-dev libwebkit2gtk-4.1-dev librsvg2-dev patchelf xdg-utils` |
| Fedora | `sudo dnf install gcc openssl-devel webkit2gtk4.1-devel librsvg2-devel` |
| Arch | `sudo pacman -S base-devel openssl webkit2gtk-4.1 librsvg` |
| macOS | Xcode command line tools: `xcode-select --install` |
| Windows | [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with "Desktop development with C++"; WebView2 is part of Windows 10/11 |
| FreeBSD | `doas pkg install rust node npm pkgconf webkit2-gtk_41 librsvg2-rust` |

```sh
npm install
npm run tauri dev      # run with hot reload
npm run tauri build    # installers in src-tauri/target/release/bundle
```

On FreeBSD (and other BSDs), Tauri's CLI isn't available, so build the web UI
with `npm run build` and then run `sh scripts/package-freebsd.sh`, which
compiles the app and makes a tarball in `dist-bundles/`.

Backend tests run against throwaway repositories (they need the `git` command):

```sh
cd src-tauri && cargo test
```

`npm run check` checks the UI's types and runs its tests.

### Continuous integration and releases

Everything is built by [GitHub Actions](https://github.com/bmickov/Arbor/actions)
from the workflows in `.github/workflows`:

- **CI** (`ci.yml`) runs on every push to `main` and every pull request,
  except when only documentation changed: type checks, the backend tests on
  Linux, macOS and Windows, then builds the installers for every platform
  (`build.yml`): Windows x64 (`.exe` and `.msi`), macOS universal (`.dmg`),
  Linux x64 and arm64 (`.deb`, `.rpm`, AppImage) and FreeBSD x64 (`.tar.gz`).
  Each run keeps them as downloadable *Artifacts* for 90 days. To start it by
  hand, choose *Run workflow* on its page in the Actions tab.
- **Releases** (`release.yml`): bump the version in `package.json`,
  `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json`, run `cargo check` in
  `src-tauri` so `Cargo.lock` picks up the new version, commit, and push to
  `main`. (CI also sets the version and date in the AppStream metadata,
  `src-tauri/linux/app.arbor.git.metainfo.xml`; `scripts/update-metainfo.sh`
  does the same locally.) Once that commit's checks and tests pass, CI tags
  it (`v1.2.3`) and starts the Release workflow, which builds everything and
  publishes a GitHub release with all installers and a `SHA256SUMS.txt`
  (Arbor's update check finds new versions through that file, so keep it and
  the installers' names as they are). Pushes that don't change the version
  don't release anything. CI fails if the three version numbers disagree.

  You can also push a tag yourself:
  `git tag v1.2.3 && git push origin v1.2.3`. That releases right away,
  without waiting for the tests; CI then sees the tag exists and leaves it
  alone.

  Tags with a suffix (`v1.2.3-beta.1`) are published as pre-releases. If a
  platform's build fails or times out, the release is published with the
  others and its notes say what's missing. GitHub locks this repository's
  releases once they're published (*immutable releases*): files can't be added
  or replaced, and a version can't be released twice, so what was missing
  comes with the next version.
- **Snap** (`snap/snapcraft.yaml`): the Release workflow also builds the snap
  for amd64 and arm64, and publishes it to the Snap Store when the
  `SNAPCRAFT_STORE_CREDENTIALS` secret is set: to `edge`, or the channel in
  the `SNAP_CHANNEL` repository variable. The GitHub release doesn't depend on
  it. To build a snap from any branch, run the Snap workflow (`snap.yml`) by
  hand. See [docs/snap.md](docs/snap.md).
- **Code signing** is optional. macOS builds are ad-hoc signed; to sign and
  notarize with an Apple Developer ID, add the repository secrets listed in
  `build.yml`.

## How it's built

- `src-tauri/src/git/` — all Git logic, on libgit2 via the `git2` crate
  (`vendored-libgit2`, so it doesn't depend on the system's libgit2 version).
  Each module is stateless: it opens the repository, does one job, returns data.
  `net.rs` is the exception: it fetches, pushes and clones with the `git`
  program, and leaves that to libgit2 where there's none (and on Windows)
- `src-tauri/src/ask.rs` — the questions ssh and git ask while they work,
  passed on to Arbor's window; `agent.rs` has commit messages written;
  `cli.rs` is the command line; `update.rs` finds and installs new versions
- `src-tauri/src/lib.rs` — Tauri commands; libgit2 work runs on worker threads
- `src/` — Svelte 5 UI. `lib/state.svelte.ts` holds app state and the `run()`
  wrapper (busy state, errors, auth prompts, auto-stash, refresh);
  `lib/actions.ts` holds user-facing operations; `lib/drag.svelte.ts` is a
  pointer-based drag-and-drop layer (HTML5 drag-and-drop is unreliable in WebKitGTK).
- `src-tauri/src/platform.rs` and `src/lib/platform.ts` — the few things that
  differ between operating systems (opening files and terminals, running hooks
  on Windows, shortcut labels and paths).

## Security

Repositories can come from anyone, so Arbor is careful with what it runs and
where it writes:

- **Nothing runs just because you opened or browsed a repository.** Arbor
  works through libgit2, which doesn't run filters or hooks. Where it hands
  work to the `git` program on its own (a background index refresh, blame,
  what's in Git LFS), the repository's hooks, `core.fsmonitor` and textconv
  are off, and files don't go through filter programs that the repository's
  own config names, other than Git LFS's and the git-crypt you have installed.
  (They do when you stage a file or switch branches, as with git.) The
  automatic fetch doesn't use the
  `git` program in a repository whose own config names programs for talking
  to its remotes. Hooks run when git would run them: when you commit, push,
  switch branches or merge.
- **Signatures are checked with your own GPG or SSH program**, from your
  global git settings. A repository that names a different one in its own
  config isn't checked automatically (`git verify-commit` still works), and
  its program only runs when you sign a commit.
- **Files are only written or deleted inside the working tree.** Paths
  that would leave it (`..`, absolute paths, `.git`, a symlinked folder) are
  refused, including ones read from Arbor's undo journal. Where a link has
  taken a file's place, putting the file back replaces the link, and never
  writes to what it points to.
- **Open doesn't run programs.** Opening a script, executable or shortcut
  from a repository (or a link to one) shows its folder instead, and only web
  and mail links are opened, never other link types.
- **The window shows only Arbor's own pages**, under a strict Content
  Security Policy: text from repositories is always shown as text.
- **Updates are checked before they're installed**: downloads come only
  from this repository's GitHub releases over HTTPS and must match the
  release's SHA-256 checksums, and nothing is installed until you ask.
- **Passwords and passphrases stay in memory** until you quit, and only the
  ones that worked, or in your system's git credential helper; Arbor never
  writes them to disk.
- **An AI agent gets only what you send it.** It runs when you ask for a
  message, not before; it gets the staged changes, the branch's name and the
  latest commit titles; and it starts in an empty folder, not allowed to run
  or change anything, since a change can contain text meant to mislead it.
  (A command of your own does what you made it to do.)

Found a problem? Please report it privately through GitHub's
[security advisories](https://github.com/bmickov/Arbor/security/advisories/new)
rather than a public issue.

## Known limits

- Signing uses the `gpg` and `ssh-keygen` programs, like Git. GnuPG asks for
  passphrases in its own window. On Windows, an SSH key with a passphrase needs
  to be in ssh-agent.
- On Windows, fetching and pushing go through libgit2 rather than your git and
  ssh: it uses ssh-agent and `~/.ssh/id_*` keys, but doesn't read
  `~/.ssh/config`.
- A rebase paused by Arbor is Arbor's own (Continue/Skip/Abort in Arbor);
  `git rebase --continue` doesn't know about it. Cherry-picks and reverts use
  git's own state, so the command line can finish those too.
- Rebasing leaves merge commits out, as `git rebase` does: the commits they
  brought in are put in one line.
- LFS needs `git` and `git-lfs` installed, since libgit2 can't run the LFS
  filter itself. Other filters, sparse checkouts and partial clones need `git`
  too. Adding or removing submodules is
  left to the git CLI (listing, cloning, updating and opening them works).
- Pull requests are opened on the hosting site's own page; Arbor doesn't list
  or review them inside the app.
- On Windows, Git hooks run through Git for Windows' `sh`, so hooks need
  [Git for Windows](https://git-scm.com) to be installed.
- Other BSDs (OpenBSD, NetBSD) should build the same way as FreeBSD with
  `scripts/package-freebsd.sh`, but only FreeBSD is built and tested by CI.

## License

Copyright (C) 2026 The Arbor authors

Arbor is free software: you can redistribute it and/or modify it under the
terms of the [GNU General Public License](LICENSE) as published by the Free
Software Foundation, either version 3 of the License, or (at your option) any
later version.

Arbor is distributed in the hope that it will be useful, but WITHOUT ANY
WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR
A PARTICULAR PURPOSE. See the GNU General Public License for more details.

In short: you may use, share and change Arbor freely, but if you distribute
it, or a modified version, you must do so under the same license and make the
source code available. The fonts and libraries it bundles have their own
licenses, all compatible with the GPL; see
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Contributions are welcome. By sending a pull request you agree to license
your contribution under the same terms.
