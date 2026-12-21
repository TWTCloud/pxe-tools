# APT channels

[Guide en français](operations.md#canaux-apt-et-promotion)

## Subscribe to Test

Stable is the default APT channel. On a validation host with the channel
selector, open **Paramètres → Mises à jour → Canal de mise à jour**, select **Test**,
and save. The console uses that suite for its own APT operations. Switching
back to Stable keeps the installed version until a newer Stable becomes
available.

For command-line use, edit the existing PXE Tools source on the validation
host. Use `test main` in the `.list` entry or `Suites: test` in the `.sources`
file. Keep the approved signing key and the repository URL
`https://packages.pxetools.com/apt/`. Configure a single PXE Tools suite in
the system APT sources. Use the console selector to preserve ownership
evidence for the source created by `setup`. [Signing key and setup](../README.md#apt-on-debian-13)

```sh
sudo apt update
apt list --all-versions pxe-tools
sudo apt install "pxe-tools=VERSION"
```

Replace `VERSION` with the exact Debian candidate version. If you use the
optional Ansible module, include `"pxe-tools-ansible=VERSION"` in the same
command. To return to Stable on the command line, restore `stable` in the
source and refresh the package indexes. Installing an older package requires
an explicit decision and a separate command.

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
   three publicly served Test packages with the original build artifact,
   publishes them to Stable, and creates the tag and featured GitHub release
   with the core changelog.

`APT_TEST_CHANNEL=true` has been enabled since 20 December 2026: every merge
on `main` publishes to Test. Removing the variable pauses Test while Stable
keeps renewing. The first promotion is done with William.
[Publication and recovery runbook](../packaging/ci/README.md#parcours-ordinaire)
