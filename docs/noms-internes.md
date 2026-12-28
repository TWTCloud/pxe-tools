# Noms internes de TWT Deploy

[Read in English](#internal-names)

Certains noms internes gardent `pxe-tools`. C’est normal. Vous verrez encore ce nom dans les chemins comme `/etc/pxe-tools` et `/var/lib/pxe-tools`, les unités systemd, les comptes de service, la source et la clé APT, le service Compose et les profils de dépôt. Les volumes, les variables `PXE_*`, la base et ses marqueurs, les cookies, les en-têtes et les certificats gardent leur identité.

Conservez ces noms pour que votre serveur retrouve sa configuration et ses données. Après le changement de paquet, installez TWT Deploy avec `sudo apt install twt-deploy` et lancez `sudo twt-deploy setup` pour une installation neuve. La commande `pxe-tools` reste acceptée.

## Internal names

Some internal names still use `pxe-tools`. This is expected. You will still see it in paths such as `/etc/pxe-tools` and `/var/lib/pxe-tools`, systemd units, service accounts, the APT source and key, the Compose service, and repository profiles. Volumes, `PXE_*` variables, the database and its markers, cookies, headers, and certificates also retain their identifiers.

Keep these names so the server can find its configuration and data. After the package rename, run `sudo apt install twt-deploy` and then `sudo twt-deploy setup` for a new installation. The `pxe-tools` command remains available.
