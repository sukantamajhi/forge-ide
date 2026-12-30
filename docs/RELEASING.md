# Making a release

Pushing a version tag builds the Windows and Linux files on GitHub and collects them in a **draft** release. Nobody sees it, and
nobody is offered the update, until you publish the draft.

## Steps

1. **Set the version** (Git Bash on Windows, or Linux). This changes `Cargo.toml`, `Cargo.lock` and the website's download links:

   ```sh
   make set-version V=0.4.0
   ```

2. **Write what is new** in `docs/releases/0.4.0.md`. It becomes the text of the release page, which is what **What's New** opens
   in the app. Copy the last one and keep the download table and the upgrade section.

   Then add the version at the top of `site/changelog/index.html`, with a link in its list of versions. If you
   changed `site/css` or `site/js`, raise the `?v=1` in every page, because browsers keep those files for a year.

3. **Run the tests:**

   ```sh
   cargo test --workspace --no-fail-fast
   ```

4. **Commit, tag and push.** The tag must be `v` followed by the version, or the build stops:

   ```sh
   git add -A
   git commit -m "Release 0.4.0"
   git tag v0.4.0
   git push origin main v0.4.0
   ```

5. **Wait for the build** under [Actions](https://github.com/sukantamajhi/forge-ide/actions). It makes these files:

   | File | For |
   |---|---|
   | `Bracer-Setup-0.4.0.exe` and `.sha256` | Windows, and the in-app updater, which needs both |
   | `bracer-0.4.0-linux-x86_64.tar.gz` and `.sha256` | `site/install.sh` and installing by hand |
   | `bracer_0.4.0_amd64.deb` and `.sha256` | Ubuntu and Debian |

6. **Try the files.** Open the draft on the [releases page](https://github.com/sukantamajhi/forge-ide/releases), download the
   setup and the `.deb`, install them, and open a folder.

7. **Publish:** Edit the draft, leave **Set as the latest release** ticked, and press **Publish release**. From then on
   Check for Updates offers it. Deploy the website after this, not before: its links point at the new files.

Do not rename the files: the updater looks for `Bracer-Setup-<version>.exe` and its `.sha256`, and `install.sh` for `bracer-<version>-linux-x86_64.tar.gz`.

## When something goes wrong

- **The build failed:** fix it, commit, then move the tag and push again. This is fine as long as the release is not published.

  ```sh
  git tag -f v0.4.0
  git push origin main
  git push --force origin v0.4.0
  ```

  If a draft was already made, delete it first.
- **A published release is broken:** do not replace its files. Release the next version (`0.4.1`) with the fix, so people who
  already updated get it too.
- **Pushing is refused because of the "workflow" scope:** the sign-in Git uses may not change files in `.github/workflows`.
  Run `gh auth refresh -s workflow` and push again.

## Building the files yourself

You do not need this for a release, but it is useful for trying the packages.

- **Windows** (Rust, Visual Studio Build Tools with C++, [Inno Setup 6](https://jrsoftware.org/isinfo.php)): `make package-windows`
- **Linux:** `make linux-deps` once, then `make package-linux package-deb`. On Windows the same commands go through WSL2.
- **Linux, exactly as GitHub does it** (needs Docker): `docker compose run --rm package-linux`

Everything lands in `dist/`. A `.deb` or archive built directly on a newer system only runs on systems at least that new; the
Docker build uses Ubuntu 22.04 for that reason. Publish the ones GitHub or Docker made.
