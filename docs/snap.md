# Arbor on the Snap Store

The snap is described by [`snap/snapcraft.yaml`](../snap/snapcraft.yaml). It's
built the way the other Linux packages are (Tauri's `.deb`, unpacked into the
snap) on Ubuntu 22.04's libraries, for amd64 and arm64.

It uses **classic confinement**: Arbor runs like any other app, not in a
sandbox. A Git client has to open repositories in any folder, and run the
git, ssh and gpg on your computer, your editor, diff and merge tools, Git
hooks and credential helpers; a sandboxed snap can do none of that well.

**It isn't in the Snap Store yet**: the store reviews classic snaps before
they're published (step 3 below). Until then, build it as described here, or
use the [.deb](https://github.com/bmickov/Arbor/releases/latest).

## Build and try it

```sh
sudo snap install snapcraft --classic
snapcraft                                              # builds the committed project in an LXD container
sudo snap install --dangerous --classic ./arbor_*.snap # --dangerous: not signed by the store
arbor
```

Commit changes before building: the build clones the project.
`snapcraft remote-build` builds amd64 and arm64 on Launchpad instead of
locally, and the Snap workflow builds both on GitHub (see below). A snap
installed from a file isn't updated by the store; `sudo snap remove arbor`
before installing it from the store.

## Publish

Once, with your Snapcraft (Ubuntu One) account:

1. Have the `arbor` name registered to your account (`snapcraft register arbor`,
   or a name dispute if someone else holds it).
2. Let CI publish: run
   `snapcraft export-login --snaps arbor --acls package_access,package_push,package_update,package_release -`
   and save the output as the repository secret `SNAPCRAFT_STORE_CREDENTIALS`.
3. Ask for classic confinement, in the **store-requests** category on
   [forum.snapcraft.io](https://forum.snapcraft.io). The reviewers grant it
   to kinds of software that can't work confined; Git clients are among them
   (GitKraken and Sublime Merge are classic snaps). Say why Arbor needs it:
   it opens repositories anywhere on the computer, runs the user's git (for
   pushes, Git LFS and hooks), ssh and gpg (signing), their editor and
   external diff and merge tools, credential helpers (Git Credential
   Manager, libsecret) and a terminal in a repository's folder. Until it's
   granted, every upload waits for manual review, and the publishing step on
   GitHub Actions fails. The snaps are built all the same, and the GitHub
   release isn't affected.

The Release workflow (`.github/workflows/release.yml`) builds the snap for
each new version, alongside the other platforms, and uploads it to the `edge`
channel. Set the repository variable `SNAP_CHANNEL` to `stable` (or
`candidate`, `beta`) to publish there instead; pre-releases always go to
`edge`. The GitHub release doesn't wait for the snap. You can also promote a
revision from `edge` to `stable` on the snap's page at snapcraft.io (Releases
tab), after trying it with `sudo snap install arbor --edge --classic`.

To build a snap from any branch without releasing, run the Snap workflow
(`.github/workflows/snap.yml`) by hand (Actions → Snap → Run workflow): the
amd64 and arm64 snaps are the run's artifacts (`snap-amd64`, `snap-arm64`),
and you can publish them to a channel from the same form.

## How the classic snap works

A classic snap runs on the computer itself, so the snap carries the GTK,
WebKitGTK and Mesa it was built with (from Ubuntu 22.04), and nothing of
those may come from the computer, which may run another release or
distribution:

- snapcraft points every program and library in the snap at the snap's
  libraries and the core22 base's (`enable-patchelf`).
- [`snap/local/classic-prime.sh`](../snap/local/classic-prime.sh), run while
  building, points WebKitGTK at its helper programs in the snap and writes
  the caches for gdk-pixbuf's image loaders, GTK's input methods, GIO's
  modules and the GSettings schemas.
- [`snap/local/arbor-launch`](../snap/local/arbor-launch) starts Arbor with
  GTK, GLib, GStreamer and Mesa pointed at the snap's modules and drivers. It
  records what it changed, and Arbor gives every program it starts (git,
  editors, terminals, merge tools) the session's environment back.

Arbor draws with the processor in the snap. The Mesa drivers of Ubuntu 22.04
are from 2023: on some graphics cards they lost pieces of the window, and
without a driver for the card (NVIDIA's, for one) they emulate it, which is
slower than drawing without a card at all. To try the graphics card anyway,
start Arbor with `WEBKIT_DISABLE_COMPOSITING_MODE=0 arbor`.

The snap is packed with lzo rather than snapcraft's default, xz. It's larger
to download, and starts several times faster after a boot.

## What's different in the snap

- **Updates** come from the Snap Store, a few times a day. Preferences → Updates
  says so instead of checking GitHub; `snap refresh arbor` updates right away.
- **git** isn't installed along with the snap, as it is with the .deb and
  .rpm. Arbor uses your computer's: install it if it's missing.

The rest is the same. The repository list is in `~/.config/arbor` and the
preferences in `~/.local/share/app.arbor.git`, so they're shared with a .deb,
.rpm or AppImage install.
