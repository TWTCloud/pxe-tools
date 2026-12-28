# APT channels

[Guide en français](operations.md#canaux-apt-et-promotion)

## Subscribe to Test

Stable is the default APT channel. The one-line installer accepts `--test` to
install from Test. Use it on a test server only:

```sh
curl -fsSL https://www.pxetools.com/install.sh | bash -s -- --test
```

On a validation host already installed from Stable, open **Paramètres → Mises à
jour → Canal de mise à jour**, select **Test**, and save. The console uses that
suite for its own APT operations. Switching back to Stable keeps the installed
version until a newer Stable becomes available.

For command-line use, edit the existing APT source on the validation
host. Use `test main` in the `.list` entry or `Suites: test` in the `.sources`
file. Set `Signed-By` or `signed-by=` to
`/usr/share/keyrings/twt-deploy-test-archive-keyring.gpg`. Keep the repository URL
`https://packages.pxetools.com/apt/`. Configure a single suite for this repository in the system APT sources. Use the console selector to preserve ownership
evidence for the source created by `setup`. [Signing key and setup](../README.md#apt-on-debian-13)

```sh
sudo apt update
apt list --all-versions twt-deploy
sudo apt install "twt-deploy=VERSION"
```

Replace `VERSION` with the exact Debian candidate version. If you use the
optional Ansible module, include `"twt-deploy-ansible=VERSION"` in the same
command. To return to Stable on the command line, restore `stable` in the
source and use `/usr/share/keyrings/twt-deploy-stable-archive-keyring.gpg`, then refresh the package indexes. The console follows at its next check.
Installing an older package requires an explicit decision and a separate
command.

### Source and console setting

The console reads the suite of the APT source at each update check and
before each installation. The latest decision applies:

| What happened | Channel used by the console |
|---|---|
| Server installed from Test, or source edited to `test` | Test, from the next check |
| Channel saved in the console | The saved channel, even if the source names the other suite |
| Source edited again after that | The suite now in the source |
| Source missing, or does not match the TWT Deploy repository | Unchanged; updates are reported as unavailable |

The console never rewrites the source. `apt upgrade` run in a terminal always
follows the source, whatever the console setting. When the channel changes, an
offer found on the other channel is discarded and must be reviewed again. The
console only offers versions newer than the installed one.

## Promote a release

1. On a checkout of `main` with the current APT tags, run
   `python3 packaging/ci/prepare-release.py` to preview the version and
   changelogs. Run it with `--write` to create the drafts locally, then
   review them and open the version PR.
2. After merge and a successful build, install the exact numbered version
   from Test and verify it on a validation host. Test keeps the last eight
   versions by their order on `main`.
3. William opens **Promote APT version** in GitHub Actions, selects `main`,
   enters that Debian version, and runs the workflow. It compares all
   publicly served Test packages, including the archive keyring, with the original build artifact,
   publishes them to Stable, and creates the tag and featured GitHub release
   with the core changelog.

`APT_TEST_CHANNEL=true` has been enabled since 20 December 2026: every merge
on `main` publishes to Test. Removing the variable pauses Test while Stable
keeps renewing. The first promotion is done with William.
[Publication and recovery runbook](../packaging/ci/README.md#parcours-ordinaire)
