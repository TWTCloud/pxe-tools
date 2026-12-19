// SPDX-License-Identifier: LGPL-3.0-only

use crate::{instance_secrets, web::ErrorBox};
use serde::{Deserialize, Serialize};

pub(in crate::web) const LOCALES: &[(&str, &str)] = &[
    ("en-US", "Anglais (États-Unis)"),
    ("en-GB", "Anglais (Royaume-Uni)"),
    ("fr-FR", "Français (France)"),
    ("fr-CA", "Français (Canada)"),
    ("de-DE", "Allemand (Allemagne)"),
    ("es-ES", "Espagnol (Espagne)"),
    ("it-IT", "Italien (Italie)"),
    ("nl-NL", "Néerlandais (Pays-Bas)"),
    ("pt-BR", "Portugais (Brésil)"),
    ("pt-PT", "Portugais (Portugal)"),
];

#[derive(Deserialize, Serialize)]
pub(in crate::web) struct Unattended {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    username: String,
    computer_name: String,
    locale: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed_password: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    server: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed_product_key: Option<String>,
}

impl Unattended {
    pub(in crate::web) fn new(
        username: &str,
        computer_name: &str,
        locale: &str,
        password: &str,
    ) -> Result<Option<Self>, ErrorBox> {
        let valid_user = (1..=20).contains(&username.len())
            && username.bytes().any(|byte| byte.is_ascii_alphanumeric())
            && username
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            && !username.ends_with('.')
            && !matches!(
                username.to_ascii_lowercase().as_str(),
                "administrator"
                    | "administrateur"
                    | "guest"
                    | "invité"
                    | "defaultaccount"
                    | "wdagutilityaccount"
                    | "system"
                    | "defaultuser0"
            );
        if !valid_user
            || !valid_computer_name(computer_name)
            || username.eq_ignore_ascii_case(computer_name)
            || !valid_password(password)
            || !valid_locale(locale)
        {
            return Ok(None);
        }
        Ok(Some(Self {
            username: username.into(),
            computer_name: computer_name.into(),
            locale: locale.into(),
            sealed_password: Some(instance_secrets::seal(password.as_bytes())?),
            server: false,
            sealed_product_key: None,
        }))
    }

    /// Windows Server sets the built-in Administrator password instead of creating an account.
    pub(in crate::web) fn server(
        computer_name: &str,
        locale: &str,
        password: &str,
        product_key: &str,
    ) -> Result<Option<Self>, ErrorBox> {
        let product_key = product_key.trim().to_ascii_uppercase();
        if !valid_computer_name(computer_name)
            || !valid_password(password)
            || !meets_server_complexity(password)
            || !valid_locale(locale)
            || !(product_key.is_empty() || valid_product_key(&product_key))
        {
            return Ok(None);
        }
        Ok(Some(Self {
            username: String::new(),
            computer_name: computer_name.into(),
            locale: locale.into(),
            sealed_password: Some(instance_secrets::seal(password.as_bytes())?),
            server: true,
            sealed_product_key: if product_key.is_empty() {
                None
            } else {
                Some(instance_secrets::seal(product_key.as_bytes())?)
            },
        }))
    }

    pub(in crate::web) fn computer_name(&self) -> &str {
        &self.computer_name
    }

    pub(in crate::web) fn forget_secrets(&mut self) {
        self.sealed_password = None;
        self.sealed_product_key = None;
    }

    /// Without a report URL, the SSH script confirms the first boot instead.
    pub(in crate::web) fn xml(&self, report_url: Option<&str>) -> Result<Option<String>, ErrorBox> {
        let Some(sealed_password) = self.sealed_password.as_deref() else {
            return Ok(None);
        };
        let password = instance_secrets::open(sealed_password)?;
        let password = xml_escape(std::str::from_utf8(&password)?);
        let product_key = match self.sealed_product_key.as_deref() {
            Some(sealed) => format!(
                "\n      <ProductKey>{}</ProductKey>",
                xml_escape(std::str::from_utf8(&instance_secrets::open(sealed)?)?)
            ),
            None => String::new(),
        };
        let computer_name = xml_escape(&self.computer_name);
        let locale = xml_escape(&self.locale);
        let specialize = format!(
            r#"    <component name="Microsoft-Windows-Shell-Setup" processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS">
      <ComputerName>{computer_name}</ComputerName>{product_key}
    </component>"#
        );
        let (accounts, server_screens) = if self.server {
            (
                format!(
                    r#"      <UserAccounts>
        <AdministratorPassword><Value>{password}</Value><PlainText>true</PlainText></AdministratorPassword>
      </UserAccounts>"#
                ),
                "\n        <HideLocalAccountScreen>true</HideLocalAccountScreen>",
            )
        } else {
            let username = xml_escape(&self.username);
            (
                format!(
                    r#"      <UserAccounts>
        <LocalAccounts>
          <LocalAccount wcm:action="add">
            <Password><Value>{password}</Value><PlainText>true</PlainText></Password>
            <Group>Administrators</Group>
            <Name>{username}</Name>
          </LocalAccount>
        </LocalAccounts>
      </UserAccounts>"#
                ),
                "",
            )
        };
        let oobe = format!(
            r#"  <settings pass="oobeSystem">
    <component name="Microsoft-Windows-International-Core" processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS">
      <InputLocale>{locale}</InputLocale>
      <SystemLocale>{locale}</SystemLocale>
      <UILanguage>{locale}</UILanguage>
      <UserLocale>{locale}</UserLocale>
    </component>
    <component name="Microsoft-Windows-Shell-Setup" processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS">
{accounts}
      <OOBE>
        <HideEULAPage>true</HideEULAPage>{server_screens}
        <HideOEMRegistrationScreen>true</HideOEMRegistrationScreen>
        <HideOnlineAccountScreens>true</HideOnlineAccountScreens>
        <HideWirelessSetupInOOBE>true</HideWirelessSetupInOOBE>
        <ProtectYourPC>3</ProtectYourPC>
      </OOBE>
    </component>
  </settings>"#
        );
        Ok(Some(render(report_url, &specialize, &oobe)))
    }
}

fn valid_computer_name(name: &str) -> bool {
    (1..=15).contains(&name.len())
        && name.bytes().any(|byte| byte.is_ascii_alphabetic())
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn valid_password(password: &str) -> bool {
    (8..=127).contains(&password.encode_utf16().count())
        && password.chars().all(|character| {
            !character.is_control() && !matches!(character, '\u{fffe}' | '\u{ffff}')
        })
}

fn valid_locale(locale: &str) -> bool {
    LOCALES.iter().any(|(code, _)| *code == locale)
}

// The default Windows Server policy rejects a password without three character
// classes or containing the account name; OOBE would then stop on that screen.
// Only ASCII punctuation counts as a symbol, and the built-in account is renamed
// on French, Spanish and Portuguese media.
fn meets_server_complexity(password: &str) -> bool {
    let classes = [
        password.chars().any(char::is_uppercase),
        password.chars().any(char::is_lowercase),
        password.chars().any(|character| character.is_ascii_digit()),
        password.chars().any(|character| character.is_ascii_punctuation()),
    ];
    let lowered = password.to_lowercase();
    classes.iter().filter(|present| **present).count() >= 3
        && !["administrator", "administrateur", "administrador"]
            .iter()
            .any(|name| lowered.contains(name))
}

// An invalid key makes Windows Setup fail; refuse it before erasing the disk.
fn valid_product_key(key: &str) -> bool {
    let groups: Vec<&str> = key.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .all(|group| group.len() == 5 && group.bytes().all(|byte| byte.is_ascii_alphanumeric()))
}

pub(super) fn interactive(report_url: &str) -> String {
    render(Some(report_url), "", "")
}

fn render(report_url: Option<&str>, specialize: &str, oobe: &str) -> String {
    let template = include_str!("../../../../tools/windows-pxe/unattend.xml");
    let template = match report_url {
        Some(url) => template.replace("@FIRST_BOOT_URL@", &xml_escape(url)),
        None => {
            let start = template
                .find("    <component name=\"Microsoft-Windows-Deployment\"")
                .expect("Windows answer file first-boot report");
            let end = start
                + template[start..]
                    .find("    </component>\n")
                    .expect("Windows answer file first-boot report end")
                + "    </component>\n".len();
            format!("{}{}", &template[..start], &template[end..])
        }
    };
    let (before, after) = template
        .split_once("@SPECIALIZE@")
        .expect("Windows answer file specialize section");
    let (middle, end) = after
        .split_once("@OOBE@")
        .expect("Windows answer file OOBE section");
    format!("{before}{specialize}{middle}{oobe}{end}")
}

fn xml_escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '&' => escaped.push_str("&amp;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::{interactive, Unattended};
    use crate::web::testing::master_key;

    const CALLBACK: &str = "http://192.0.2.10/pxe/windows/start/example/first-boot";
    const PASSWORD: &str = "Fixture <&\"' A1";

    fn server(key: &str) -> Option<Unattended> {
        master_key();
        Unattended::server("PXE-SRV-01", "fr-FR", PASSWORD, key).unwrap()
    }

    #[test]
    fn server_answer_sets_the_administrator_password_without_local_account() {
        let xml = server("").unwrap().xml(Some(CALLBACK)).unwrap().unwrap();
        assert!(xml.contains(
            "<AdministratorPassword><Value>Fixture &lt;&amp;&quot;&apos; A1</Value><PlainText>true</PlainText></AdministratorPassword>"
        ));
        assert!(xml.contains("<ComputerName>PXE-SRV-01</ComputerName>"));
        assert!(xml.contains("<UILanguage>fr-FR</UILanguage>"));
        for hidden in ["HideEULAPage", "HideLocalAccountScreen", "HideOEMRegistrationScreen", "HideOnlineAccountScreens", "HideWirelessSetupInOOBE"] {
            assert!(xml.contains(&format!("<{hidden}>true</{hidden}>")), "{hidden}");
        }
        assert!(xml.contains("<ProtectYourPC>3</ProtectYourPC>"));
        for absent in ["<LocalAccounts>", "<ProductKey>", "SkipMachineOOBE", "AutoLogon"] {
            assert!(!xml.contains(absent), "{absent}");
        }
    }

    #[test]
    fn server_answer_adds_a_normalised_product_key() {
        let xml = server(" abcde-fghij-klmno-pqrst-uvw12 ").unwrap().xml(Some(CALLBACK)).unwrap().unwrap();
        let key = xml.find("<ProductKey>ABCDE-FGHIJ-KLMNO-PQRST-UVW12</ProductKey>").unwrap();
        assert!(key < xml.find(r#"<settings pass="oobeSystem">"#).unwrap());
    }

    #[test]
    fn server_settings_refuse_weak_passwords_and_malformed_keys() {
        master_key();
        for password in ["password1", "Administrator1!x", "Ab1!", "Administrateur2026!", "Administrador2026!", "motdepasse€2026", "motdepasse 2026"] {
            assert!(Unattended::server("PXE-SRV-01", "fr-FR", password, "").unwrap().is_none(), "{password}");
        }
        for key in ["ABCDE-FGHIJ-KLMNO-PQRST", "ABCDE FGHIJ-KLMNO-PQRST-UVW12", "ABCDE-FGHIJ-KLMNO-PQRST-UVW1!"] {
            assert!(server(key).is_none(), "{key}");
        }
        assert!(Unattended::server("-PXE", "fr-FR", PASSWORD, "").unwrap().is_none());
        assert!(Unattended::server("PXE-SRV-01", "xx-XX", PASSWORD, "").unwrap().is_none());
    }

    #[test]
    fn forgetting_secrets_drops_password_and_key() {
        let mut settings = server("ABCDE-FGHIJ-KLMNO-PQRST-UVW12").unwrap();
        settings.forget_secrets();
        assert!(settings.xml(Some(CALLBACK)).unwrap().is_none());
        let stored = serde_json::to_string(&settings).unwrap();
        assert!(!stored.contains("sealed_password") && !stored.contains("sealed_product_key"));
        assert!(stored.contains(r#""server":true"#));
    }

    #[test]
    fn bindings_saved_before_server_support_still_load() {
        master_key();
        let sealed = crate::instance_secrets::seal(PASSWORD.as_bytes()).unwrap();
        let stored: Unattended = serde_json::from_value(serde_json::json!({
            "username": "pxe-local", "computer_name": "PXE-WIN11-01", "locale": "fr-FR", "sealed_password": sealed,
        }))
        .unwrap();
        assert!(!stored.server);
        let xml = stored.xml(Some(CALLBACK)).unwrap().unwrap();
        assert!(xml.contains("<Name>pxe-local</Name>") && !xml.contains("AdministratorPassword"));
        assert!(!serde_json::to_string(&stored).unwrap().contains("server"));
    }

    #[test]
    fn provisioned_answer_leaves_the_first_boot_to_the_ssh_script() {
        let xml = server("").unwrap().xml(None).unwrap().unwrap();
        assert!(!xml.contains("first-boot") && !xml.contains("Microsoft-Windows-Deployment"));
        assert!(xml.contains(r#"<settings pass="specialize">"#));
        assert!(xml.contains("<ComputerName>PXE-SRV-01</ComputerName>"));
    }

    #[test]
    fn interactive_answer_keeps_first_boot_without_password() {
        let callback = "https://fixture.invalid/pxe/windows/start/example/first-boot";
        let answer = interactive(callback);
        assert!(!answer.contains("Password"));
        assert!(answer.contains(&format!("pxe-winpe.exe first-boot {callback}</Path>")));
    }
}
