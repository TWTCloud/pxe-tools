// SPDX-License-Identifier: AGPL-3.0-only

//! Ce qu’un échec veut dire et quoi faire, d’après l’étape du catalogue où l’opération s’est
//! arrêtée. L’appareil n’envoie qu’un signal brut.

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Cause {
    pub message: &'static str,
    pub explanation: &'static str,
    pub remedies: &'static [&'static str],
}

const fn cause(
    message: &'static str,
    explanation: &'static str,
    remedies: &'static [&'static str],
) -> Cause {
    Cause {
        message,
        explanation,
        remedies,
    }
}

const BOOT_REMEDIES: &[&str] = &[
    "Vérifiez que l’appareil est branché par câble au même réseau que ce serveur.",
    "Redémarrez-le et choisissez le démarrage par le réseau dans son menu de démarrage.",
    "Relancez l’opération depuis sa fiche.",
];

const INSTALLER_REMEDIES: &[&str] = &[
    "Regardez le message affiché sur l’écran de l’appareil.",
    "Si l’appareil refuse de démarrer, désactivez Secure Boot dans les réglages de son BIOS.",
    "Relancez l’opération depuis sa fiche.",
];

const NEVER_BOOTED: Cause = cause(
    "L’appareil n’a pas démarré par le réseau.",
    "TWT Deploy n’a reçu aucune demande de démarrage de sa part.",
    BOOT_REMEDIES,
);

const NO_INSTRUCTIONS: Cause = cause(
    "L’appareil n’a pas récupéré ses consignes de démarrage.",
    "Il a demandé à démarrer par le réseau, mais le chargeur de démarrage s’est arrêté avant de lire les instructions de TWT Deploy.",
    BOOT_REMEDIES,
);

const NO_INSTALLER: Cause = cause(
    "Le programme n’a pas démarré sur l’appareil.",
    "Les fichiers de démarrage ont été envoyés, mais le programme qu’ils contiennent n’a pas donné de nouvelles. La cause la plus courante est Secure Boot, une mémoire insuffisante ou une carte réseau non reconnue.",
    INSTALLER_REMEDIES,
);

const SYSTEM_STOPPED: Cause = cause(
    "L’installation du système s’est arrêtée.",
    "L’installateur a démarré, puis s’est arrêté en partitionnant le disque ou en installant le système. Le disque peut être défectueux, trop petit, ou le serveur de paquets injoignable.",
    &[
        "Vérifiez que la connexion Internet fonctionne.",
        "Testez le disque depuis la fiche de l’appareil.",
        "Refaites l’inventaire, puis relancez l’installation.",
    ],
);

const FINISH_STOPPED: Cause = cause(
    "La finalisation de l’installation a échoué.",
    "Le système a été copié, mais sa configuration finale n’a pas abouti : le compte, le réseau ou un script de fin d’installation a échoué.",
    &[
        "Consultez le journal d’installation.",
        "Vérifiez les réglages du modèle utilisé.",
        "Relancez l’installation depuis la fiche.",
    ],
);

const NO_END: Cause = cause(
    "L’appareil n’a pas annoncé la fin de l’installation.",
    "L’installation était presque terminée. L’appareil a pu redémarrer avant de prévenir TWT Deploy.",
    &[
        "Regardez l’écran de l’appareil : le système a peut-être démarré.",
        "Sinon, relancez l’installation depuis la fiche.",
    ],
);

const NO_FIRST_BOOT: Cause = cause(
    "Le système installé n’a pas démarré.",
    "L’installation s’est terminée, mais le système n’a pas donné de nouvelles après le redémarrage.",
    &[
        "Vérifiez dans le BIOS que le disque installé démarre avant le réseau.",
        "Regardez le message affiché sur l’écran de l’appareil.",
    ],
);

const ANSIBLE_FAILED: Cause = cause(
    "La configuration Ansible a échoué.",
    "Le système est installé et démarre, mais le playbook qui devait le configurer s’est arrêté.",
    &[
        "Consultez le journal de post-installation.",
        "Corrigez le playbook ou les variables, puis relancez la configuration.",
    ],
);

const WIPE_STOPPED: Cause = cause(
    "L’effacement s’est arrêté.",
    "Tous les disques n’ont pas été effacés. Considérez que des données restent présentes.",
    &[
        "Testez les disques depuis la fiche : un disque défectueux bloque l’effacement.",
        "Relancez l’effacement.",
    ],
);

const AFTER_WIPE: Cause = cause(
    "Les disques sont effacés, mais l’appareil n’a pas terminé.",
    "L’effacement a réussi, puis l’appareil n’a pas annoncé son redémarrage ou son extinction.",
    &[
        "Regardez l’écran de l’appareil.",
        "Éteignez-le ou redémarrez-le à la main.",
    ],
);

const TEST_STOPPED: Cause = cause(
    "Le test des disques s’est arrêté.",
    "Le test n’est pas allé au bout : un disque a pu cesser de répondre, ou l’appareil a été éteint.",
    &[
        "Vérifiez que l’appareil est resté allumé pendant le test.",
        "Relancez le test depuis la fiche.",
    ],
);

const NO_RESULTS: Cause = cause(
    "Les résultats du test ne sont pas arrivés.",
    "Le test est terminé sur l’appareil, mais TWT Deploy n’a pas reçu ses résultats.",
    &["Relancez le test depuis la fiche."],
);

pub(super) const UNKNOWN: Cause = cause(
    "L’opération s’est arrêtée.",
    "TWT Deploy n’a pas d’explication pour cette étape.",
    &[
        "Consultez les messages reçus et le journal.",
        "Regardez l’écran de l’appareil, puis relancez l’opération.",
    ],
);

/// `step` est le code de l’étape du catalogue qui n’a pas abouti.
pub(super) fn explain(step: Option<&str>, ansible_failed: bool) -> Cause {
    if ansible_failed {
        return ANSIBLE_FAILED;
    }
    match step {
        Some("dhcp_request_wipe" | "dhcp_request_install" | "dhcp_request_disktest") => {
            NEVER_BOOTED
        }
        Some(
            "grub_config_served_wipe" | "grub_config_served_install" | "grub_config_served_disktest",
        ) => NO_INSTRUCTIONS,
        Some("preseed_loaded_wipe" | "preseed_loaded_install") => NO_INSTALLER,
        Some("partitioning_started") => SYSTEM_STOPPED,
        Some("late_command_started") => FINISH_STOPPED,
        Some("install_reboot_done") => NO_END,
        Some("os_first_boot") => NO_FIRST_BOOT,
        Some("ansible_started" | "ansible_finished") => ANSIBLE_FAILED,
        Some("wipe_script_started" | "wipe_disks_done") => WIPE_STOPPED,
        Some("wipe_reboot_signaled" | "wipe_poweroff") => AFTER_WIPE,
        Some("disktest_started" | "disktest_finished") => TEST_STOPPED,
        Some("disktest_results_posted") => NO_RESULTS,
        _ => UNKNOWN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn chaque_etape_a_une_explication() {
        let catalog: HashMap<String, Vec<serde_json::Value>> =
            serde_json::from_str(include_str!("../checkpoints.json")).unwrap();
        for step in catalog.values().flatten() {
            let code = step["code"].as_str().unwrap();
            let cause = explain(Some(code), false);
            assert_ne!(cause, UNKNOWN, "étape sans explication : {code}");
            assert!(!cause.remedies.is_empty(), "{code}");
        }
    }

    #[test]
    fn une_etape_inconnue_garde_une_phrase_de_repli() {
        assert_eq!(explain(None, false), UNKNOWN);
        assert_eq!(explain(Some("nouvelle_etape"), false), UNKNOWN);
        assert_eq!(explain(Some("partitioning_started"), true), ANSIBLE_FAILED);
    }
}
