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
    username: String,
    computer_name: String,
    locale: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed_password: Option<String>,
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
        let valid_computer = (1..=15).contains(&computer_name.len())
            && computer_name.bytes().any(|byte| byte.is_ascii_alphabetic())
            && !computer_name.starts_with('-')
            && !computer_name.ends_with('-')
            && computer_name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && !username.eq_ignore_ascii_case(computer_name);
        let valid_password = (8..=127).contains(&password.encode_utf16().count())
            && password.chars().all(|character| {
                !character.is_control() && !matches!(character, '\u{fffe}' | '\u{ffff}')
            });
        if !valid_user
            || !valid_computer
            || !valid_password
            || !LOCALES.iter().any(|(code, _)| *code == locale)
        {
            return Ok(None);
        }
        Ok(Some(Self {
            username: username.into(),
            computer_name: computer_name.into(),
            locale: locale.into(),
            sealed_password: Some(instance_secrets::seal(password.as_bytes())?),
        }))
    }

    pub(in crate::web) fn forget_password(&mut self) {
        self.sealed_password = None;
    }

    pub(in crate::web) fn xml(&self, report_url: &str) -> Result<Option<String>, ErrorBox> {
        let Some(sealed_password) = self.sealed_password.as_deref() else {
            return Ok(None);
        };
        let password = instance_secrets::open(sealed_password)?;
        let password = xml_escape(std::str::from_utf8(&password)?);
        let computer_name = xml_escape(&self.computer_name);
        let username = xml_escape(&self.username);
        let locale = xml_escape(&self.locale);
        let specialize = format!(
            r#"    <component name="Microsoft-Windows-Shell-Setup" processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS">
      <ComputerName>{computer_name}</ComputerName>
    </component>"#
        );
        let oobe = format!(
            r#"  <settings pass="oobeSystem">
    <component name="Microsoft-Windows-International-Core" processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS">
      <InputLocale>{locale}</InputLocale>
      <SystemLocale>{locale}</SystemLocale>
      <UILanguage>{locale}</UILanguage>
      <UserLocale>{locale}</UserLocale>
    </component>
    <component name="Microsoft-Windows-Shell-Setup" processorArchitecture="amd64" publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS">
      <UserAccounts>
        <LocalAccounts>
          <LocalAccount wcm:action="add">
            <Password><Value>{password}</Value><PlainText>true</PlainText></Password>
            <Group>Administrators</Group>
            <Name>{username}</Name>
          </LocalAccount>
        </LocalAccounts>
      </UserAccounts>
      <OOBE>
        <HideEULAPage>true</HideEULAPage>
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

pub(super) fn interactive(report_url: &str) -> String {
    render(report_url, "", "")
}

fn render(report_url: &str, specialize: &str, oobe: &str) -> String {
    let template = include_str!("../../../../tools/windows-pxe/unattend.xml")
        .replace("@FIRST_BOOT_URL@", &xml_escape(report_url));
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
    use super::interactive;

    #[test]
    fn interactive_answer_keeps_first_boot_without_password() {
        let callback = "https://fixture.invalid/pxe/windows/start/example/first-boot";
        let answer = interactive(callback);
        assert!(!answer.contains("Password"));
        assert!(answer.contains(&format!("pxe-winpe.exe first-boot {callback}</Path>")));
    }
}
