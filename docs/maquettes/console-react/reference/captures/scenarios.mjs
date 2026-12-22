/**
 * Les écrans et les états à capturer. Un scénario = une adresse, puis au besoin
 * quelques gestes. Les gestes visent des libellés visibles ou accessibles : la
 * nouvelle interface doit les garder pour rejouer le même scénario.
 *
 * `avant`, `apres` : millisecondes à faire défiler sur les minuteries, avant ou
 * après les gestes (téléchargement, installation simulée).
 * `entier` : toute la page, pas seulement ce qui tient à l'écran.
 * `largeurs` : quand l'état n'existe pas sur les deux tailles.
 */

const bouton = (page, nom) => page.getByRole("button", { name: nom, exact: true });
const clic = (page, nom) => bouton(page, nom).click();
const entree = (page, nom) => page.getByRole("menuitem", { name: nom }).click();
const titre = (page, texte) => page.getByRole("heading", { name: texte }).first().waitFor();
// La case de Kumo s’annonce « Select row » : on la vise par sa ligne.
const cocher = (page, nom) => page.getByRole("row", { name: new RegExp(`^Sélectionner ${nom} `) }).getByRole("checkbox").click();

const choisirSysteme = async (page, nom) => {
  await page.getByRole("button", { name: nom }).click();
  await titre(page, "Sur quel disque ?");
};
const choisirDisque = async (page, taille) => {
  await page.getByRole("button", { name: taille }).first().click();
  await titre(page, "Comment s’appellera-t-il ?");
};

const appareilNeuf = "/appareils/02-00-00-00-00-07";

const verifier = (page) => clic(page, "Vérifier avant d’installer");
const jusquauxReglages = async (page, systeme = "Debian 13.8", taille = "512 Go") => {
  await choisirSysteme(page, systeme);
  await choisirDisque(page, taille);
};
const action = async (page, nom) => {
  await clic(page, "Actions");
  await entree(page, nom);
};
const choisirDansListe = async (page, liste, option) => {
  await page.getByRole("combobox", { name: liste }).click();
  await page.getByRole("option", { name: option }).click();
};

export const SCENARIOS = [
  /* Accueil */
  { id: "01-accueil", titre: "Accueil", route: "/", entier: true },
  { id: "02-accueil-vide", titre: "Accueil sans aucun appareil", route: "/?parc=vide", entier: true },
  { id: "03-accueil-traitement-arrete", titre: "Accueil, service de traitement arrêté", route: "/?service=arrete", entier: true },

  /* Appareils */
  { id: "04-accueil-tache-lente", titre: "Accueil, une tâche attend depuis longtemps", route: "/?montrer=tache-lente", entier: true },
  { id: "05-accueil-secours-reseau", titre: "Accueil, système de secours absent et un réseau muet", route: "/?montrer=alpine,reseau-partiel", entier: true },
  { id: "06-accueil-vide-reseau", titre: "Accueil sans appareil, un réseau muet", route: "/?parc=vide&montrer=reseau-partiel", entier: true },
  { id: "10-appareils", titre: "Liste des appareils", route: "/appareils", entier: true },
  {
    id: "11-appareils-selection", titre: "Liste, deux appareils sélectionnés", route: "/appareils", entier: true, largeurs: [1440],
    gestes: async (page) => {
      await cocher(page, "atelier-09");
      await cocher(page, "atelier-01");
    },
  },
  { id: "12-appareils-menu-ligne", titre: "Liste, menu d’un appareil", route: "/appareils", gestes: (page) => clic(page, "Actions pour atelier-01") },
  { id: "13-appareils-vide", titre: "Liste sans aucun appareil", route: "/appareils?parc=vide", entier: true },
  { id: "14-appareils-ajout", titre: "Ajouter un appareil", route: "/appareils?ajouter=1" },
  {
    id: "15-appareils-ajout-mac", titre: "Ajouter un appareil par son adresse MAC, erreur de saisie", route: "/appareils?ajouter=1", hauteur: 1200,
    gestes: async (page) => {
      await clic(page, "Le déclarer à l’avance avec son adresse MAC");
      await page.getByLabel("Adresse MAC").fill("02:00");
      await clic(page, "Déclarer l’appareil");
    },
  },
  {
    id: "16-installation-groupee", titre: "Installation groupée", route: "/appareils", largeurs: [1440], hauteur: 1100,
    gestes: async (page) => {
      for (const nom of ["atelier-09", "atelier-01", "atelier-03"]) await cocher(page, nom);
      await clic(page, "Installer un système…");
    },
  },
  {
    id: "17-installation-groupee-verifiee", titre: "Installation groupée, après vérification", route: "/appareils", largeurs: [1440], hauteur: 1200,
    gestes: async (page) => {
      for (const nom of ["atelier-09", "atelier-01", "atelier-03"]) await cocher(page, nom);
      await clic(page, "Installer un système…");
      await clic(page, "Vérifier avant d’installer");
    },
  },

  { id: "18-appareils-operations", titre: "Liste, test de disques en cours et présence des appareils", route: "/appareils?montrer=test", entier: true },
  { id: "18a-appareils-echecs", titre: "Liste filtrée sur les échecs", route: "/appareils?etat=echecs", entier: true },
  {
    id: "19-installation-groupee-resultat", titre: "Installation groupée, résultat", route: "/appareils", largeurs: [1440], hauteur: 1200,
    gestes: async (page) => {
      for (const nom of ["atelier-09", "atelier-01", "atelier-03"]) await cocher(page, nom);
      await clic(page, "Installer un système…");
      await verifier(page);
      await page.getByRole("checkbox", { name: /J’accepte/ }).click();
      await page.getByRole("button", { name: /^Effacer et installer/ }).click();
      await titre(page, /programmée/);
    },
  },
  {
    id: "19a-installation-groupee-sur-mesure", titre: "Installation groupée, modèle sur mesure avec effacement préalable", route: "/appareils?montrer=sur-mesure", largeurs: [1440], hauteur: 1200,
    gestes: async (page) => {
      for (const nom of ["atelier-09", "atelier-03"]) await cocher(page, nom);
      await clic(page, "Installer un système…");
      await choisirDansListe(page, "Modèle d’installation", /plusieurs disques/);
      await verifier(page);
    },
  },

  /* Installation */
  { id: "20-installer-choisir-appareil", titre: "Installer : choisir l’appareil", route: "/installer", entier: true },
  { id: "21-installer-systeme", titre: "Installer : système", route: `${appareilNeuf}/installer`, entier: true },
  { id: "22-installer-disque", titre: "Installer : disque", route: `${appareilNeuf}/installer`, entier: true, gestes: (page) => choisirSysteme(page, "Debian 13.8") },
  {
    id: "23-installer-reglages", titre: "Installer : nom et réglages (Debian)", route: `${appareilNeuf}/installer`, entier: true,
    gestes: async (page) => {
      await choisirSysteme(page, "Debian 13.8");
      await choisirDisque(page, "512 Go");
    },
  },
  {
    id: "24-installer-reglages-erreurs", titre: "Installer : erreurs de saisie (Windows)", route: `${appareilNeuf}/installer`, entier: true,
    gestes: async (page) => {
      await choisirSysteme(page, "Windows 11 25H2");
      await choisirDisque(page, "512 Go");
      await clic(page, "Vérifier avant d’installer");
    },
  },
  {
    id: "25-installer-verification", titre: "Installer : vérification", route: `${appareilNeuf}/installer`, entier: true,
    gestes: async (page) => {
      await choisirSysteme(page, "Debian 13.8");
      await choisirDisque(page, "512 Go");
      await page.getByLabel("Nom de l’appareil").fill("atelier-07");
      await clic(page, "Vérifier avant d’installer");
      await titre(page, "Installer Debian 13.8 ?");
    },
  },
  {
    id: "26-installer-reglages-proxmox", titre: "Installer : nom et réglages (Proxmox)", route: `${appareilNeuf}/installer`, entier: true, avant: 40_000,
    gestes: async (page) => {
      await choisirSysteme(page, "Proxmox VE 9.2-1");
      await choisirDisque(page, "512 Go");
    },
  },
  {
    id: "22a-installer-disque-sur-mesure", titre: "Installer : disque, modèle sur mesure disponible", route: "/appareils/atelier-03/installer?montrer=sur-mesure", entier: true,
    gestes: (page) => choisirSysteme(page, "Debian 13.8"),
  },
  {
    id: "23a-installer-windows-serveur", titre: "Installer : réglages (Windows Server)", route: `${appareilNeuf}/installer?montrer=windows-serveur,ansible`, entier: true,
    gestes: (page) => jusquauxReglages(page, "Windows Server 2025"),
  },
  {
    id: "23b-installer-ansible", titre: "Installer : configuration Ansible", route: `${appareilNeuf}/installer?montrer=ansible`, entier: true,
    gestes: async (page) => {
      await jusquauxReglages(page);
      await clic(page, "Avancé : configuration Ansible");
      await page.getByRole("radio", { name: "Choisir le playbook et les variables" }).click();
    },
  },
  {
    id: "23c-installer-reservation", titre: "Installer : adresse réservée", route: "/appareils/atelier-01/installer?montrer=dhcp", entier: true,
    gestes: async (page) => {
      await jusquauxReglages(page);
      await clic(page, "Réglages du réseau");
    },
  },
  {
    id: "23d-installer-modele-ancien", titre: "Installer : modèle prévu pour une autre série", route: `${appareilNeuf}/installer?montrer=modele-ancien`, entier: true,
    gestes: async (page) => {
      await jusquauxReglages(page);
      await choisirDansListe(page, "Modèle d’installation", /Ancien serveur web/);
    },
  },
  {
    id: "25a-installer-verification-sur-mesure", titre: "Installer : vérification, modèle sur mesure", route: "/appareils/atelier-03/installer?montrer=sur-mesure", entier: true,
    gestes: async (page) => {
      await choisirSysteme(page, "Debian 13.8");
      await clic(page, "Plusieurs disques, RAID ou partitions sur mesure");
      await verifier(page);
      await titre(page, "Installer Debian 13.8 ?");
    },
  },
  {
    id: "25b-installer-pendant-test", titre: "Installer pendant un test de disques : vérification", route: "/appareils/atelier-03/installer?montrer=test", entier: true,
    gestes: async (page) => {
      await jusquauxReglages(page, "Debian 13.8", "4 To");
      await verifier(page);
      await titre(page, "Installer Debian 13.8 ?");
    },
  },
  {
    id: "25c-installer-refus-serveur", titre: "Installer : le serveur refuse, rien n’est programmé", route: `${appareilNeuf}/installer?montrer=changement`, entier: true,
    gestes: async (page) => {
      await jusquauxReglages(page);
      await page.getByLabel("Nom de l’appareil").fill("atelier-07");
      await verifier(page);
      await page.getByRole("checkbox", { name: /J’ai compris/ }).click();
      await page.getByRole("button", { name: /^Effacer le disque et installer/ }).click();
      await titre(page, "Sur quel disque ?");
    },
  },
  {
    id: "29-installer-reseau-fixe", titre: "Installer : adresse fixe (Debian)", route: `${appareilNeuf}/installer`, entier: true,
    gestes: async (page) => {
      await choisirSysteme(page, "Debian 13.8");
      await choisirDisque(page, "512 Go");
      await clic(page, "Réglages du réseau");
      await page.getByRole("radio", { name: "Fixe, que vous choisissez" }).click();
    },
  },
  { id: "27-installer-bloque-echec", titre: "Installer : inventaire à refaire", route: "/appareils/atelier-05/installer", entier: true },
  { id: "28-installer-bloque-deja-prevu", titre: "Installer : installation déjà prévue", route: "/appareils/atelier-06/installer", entier: true },

  /* Suivi */
  { id: "30-suivi-attente", titre: "Suivi : attend le démarrage", route: "/appareils/atelier-06/suivi", entier: true },
  { id: "31-suivi-en-cours", titre: "Suivi : installation en cours", route: "/appareils/atelier-04/suivi", entier: true },
  { id: "32-suivi-echec", titre: "Suivi : échec", route: "/appareils/atelier-05/suivi", entier: true },
  {
    id: "33-suivi-reussite", titre: "Suivi : réussite", route: "/appareils/atelier-06/suivi", entier: true, apres: 28_000,
    gestes: (page) => clic(page, "L’appareil démarre, tout va bien"),
  },
  { id: "34-suivi-annulation", titre: "Annuler une installation", route: "/appareils/atelier-06/suivi", gestes: (page) => clic(page, "Annuler l’installation…") },
  {
    id: "35-suivi-cloture-confirmation", titre: "Clôturer le suivi : confirmation", route: "/appareils/atelier-04/suivi",
    gestes: async (page) => {
      await clic(page, "Autres actions");
      await entree(page, "Clôturer le suivi…");
    },
  },
  {
    id: "36-suivi-clos", titre: "Suivi clôturé", route: "/appareils/atelier-04/suivi", entier: true,
    gestes: async (page) => {
      await clic(page, "Autres actions");
      await entree(page, "Clôturer le suivi…");
      await clic(page, "Clôturer le suivi");
      await titre(page, "Suivi clôturé");
    },
  },
  {
    id: "37-fiche-apres-cloture", titre: "Fiche après clôture du suivi", route: "/appareils/atelier-04/suivi", entier: true,
    gestes: async (page) => {
      await clic(page, "Autres actions");
      await entree(page, "Clôturer le suivi…");
      await clic(page, "Clôturer le suivi");
      await page.getByRole("link", { name: "Voir la fiche" }).click();
    },
  },
  { id: "38-suivi-aucun", titre: "Aucune installation à suivre", route: "/appareils/atelier-01/suivi", entier: true },

  {
    id: "39-suivi-windows-attente", titre: "Suivi Windows : affectation en attente", route: `${appareilNeuf}/installer`, entier: true,
    gestes: async (page) => {
      await jusquauxReglages(page, "Windows 11 25H2");
      await page.getByRole("radio", { name: "Répondre aux questions de Windows sur l’appareil" }).click();
      await verifier(page);
      await page.getByRole("checkbox", { name: /J’ai compris/ }).click();
      await page.getByRole("button", { name: /^Effacer le disque et installer/ }).click();
      await page.getByRole("button", { name: "Retirer l’affectation…" }).waitFor();
    },
  },
  { id: "39a-suivi-etapes-non-signalees", titre: "Suivi terminé, étapes non signalées ou supposées", route: "/appareils/atelier-01/suivi?montrer=ansible", entier: true },
  { id: "39b-operation-effacement", titre: "Suivi d’un effacement", route: "/appareils/atelier-03/operation?montrer=effacement", entier: true },
  { id: "39c-operation-test", titre: "Suivi d’un test de disques", route: "/appareils/atelier-03/operation?montrer=test", entier: true },
  { id: "39d-operation-test-echec", titre: "Test de disques en échec", route: "/appareils/atelier-03/operation?montrer=test-echec", entier: true },
  { id: "39e-operation-test-attente", titre: "Test de disques en attente", route: "/appareils/atelier-03/operation?montrer=test-attente", entier: true },
  { id: "39f-operation-cloture", titre: "Clôturer le suivi d’un effacement", route: "/appareils/atelier-03/operation?montrer=effacement", gestes: (page) => clic(page, "Clôturer le suivi…") },

  /* Fiche d'un appareil */
  { id: "40-fiche-vue-ensemble", titre: "Fiche : vue d’ensemble", route: "/appareils/atelier-03", entier: true },
  { id: "41-fiche-materiel", titre: "Fiche : matériel", route: "/appareils/atelier-03/materiel", entier: true },
  { id: "42-fiche-disques", titre: "Fiche : disques", route: "/appareils/atelier-03/disques", entier: true },
  { id: "43-fiche-activite", titre: "Fiche : activité", route: "/appareils/atelier-03/activite", entier: true },
  { id: "44-fiche-reglages", titre: "Fiche : réglages", route: "/appareils/atelier-03/reglages", entier: true, gestes: (page) => clic(page, "Réglages avancés") },
  { id: "45-fiche-echec", titre: "Fiche : échec", route: "/appareils/atelier-05", entier: true },
  { id: "46-fiche-programmee", titre: "Fiche : installation programmée", route: "/appareils/atelier-06", entier: true },
  { id: "47-fiche-installation", titre: "Fiche : installation en cours", route: "/appareils/atelier-04", entier: true },
  { id: "48-fiche-inventaire", titre: "Fiche : inventaire en cours", route: "/appareils/labo-01", entier: true },
  { id: "49-fiche-jamais-demarre", titre: "Fiche : appareil jamais démarré", route: "/appareils/labo-02", entier: true },
  {
    id: "50-fiche-schema-ouvert", titre: "Schéma, nœud déplié", route: "/appareils/atelier-03", entier: true,
    gestes: (page) => page.getByRole("button", { name: /Démarrage par le réseau/ }).filter({ visible: true }).first().click(),
  },
  { id: "51-fiche-menu-actions", titre: "Fiche : menu Actions", route: "/appareils/atelier-03", gestes: (page) => clic(page, "Actions") },
  {
    id: "52-dialogue-redemarrer", titre: "Redémarrer un appareil", route: "/appareils/atelier-03",
    gestes: async (page) => {
      await clic(page, "Actions");
      await entree(page, "Redémarrer…");
    },
  },
  {
    id: "53-dialogue-tester", titre: "Tester les disques", route: "/appareils/atelier-03",
    gestes: async (page) => {
      await clic(page, "Actions");
      await entree(page, "Tester les disques…");
    },
  },
  {
    id: "54-dialogue-effacer", titre: "Effacer des disques", route: "/appareils/atelier-03", hauteur: 1200,
    gestes: async (page) => {
      await clic(page, "Actions");
      await entree(page, "Effacer des disques…");
      await page.getByRole("checkbox", { name: /4\sTo/ }).first().click();
    },
  },
  { id: "55-dialogue-supprimer", titre: "Supprimer un appareil", route: "/appareils/atelier-03/reglages", gestes: (page) => clic(page, "Supprimer…") },

  { id: "56-fiche-test-echec", titre: "Fiche : test de disques en échec", route: "/appareils/atelier-03?montrer=test-echec", entier: true },
  { id: "56a-fiche-test-attente", titre: "Fiche : test en attente du démarrage", route: "/appareils/atelier-03?montrer=test-attente", entier: true },
  {
    id: "56b-fiche-demande", titre: "Fiche : redémarrage demandé", route: "/appareils/atelier-03", entier: true, apres: 4_000,
    gestes: async (page) => {
      await action(page, "Redémarrer…");
      await clic(page, "Redémarrer");
    },
  },
  { id: "56d-fiche-commande-echec", titre: "Fiche : une commande n’a pas pu partir", route: "/appareils/atelier-03?montrer=commande-echec", entier: true },
  { id: "56c-fiche-attend-instruction", titre: "Fiche : allumé, attend une instruction", route: appareilNeuf, entier: true },
  {
    id: "57-fiche-effacement", titre: "Fiche : effacement demandé", route: "/appareils/atelier-03", entier: true,
    gestes: async (page) => {
      await clic(page, "Actions");
      await entree(page, "Effacer des disques…");
      await page.getByRole("checkbox", { name: /4\sTo/ }).first().click();
      await page.getByLabel("Saisissez EFFACER pour confirmer").fill("EFFACER");
      await clic(page, "Effacer 1 disque");
      await page.getByRole("link", { name: "atelier-03", exact: true }).first().click();
    },
  },
  {
    id: "58-fiche-test", titre: "Fiche : test de disques demandé", route: "/appareils/atelier-03", entier: true,
    gestes: async (page) => {
      await clic(page, "Actions");
      await entree(page, "Tester les disques…");
      await clic(page, "Lancer le test");
      await page.getByRole("link", { name: "atelier-03", exact: true }).first().click();
    },
  },

  { id: "59-fiche-materiel-detail", titre: "Fiche : matériel, relevé complet", route: "/appareils/atelier-03/materiel", entier: true, gestes: (page) => clic(page, "Tout le détail du relevé") },
  { id: "59a-fiche-disques-smart", titre: "Fiche : disques, relevé de santé", route: "/appareils/atelier-03/disques", entier: true, gestes: (page) => page.getByRole("button", { name: "Relevé de santé (SMART) et détails techniques" }).first().click() },
  { id: "59b-fiche-activite-journal", titre: "Fiche : activité, journal de l’appareil", route: "/appareils/atelier-03/activite", entier: true, gestes: (page) => clic(page, "Journal de l’appareil") },
  { id: "59c-fiche-reglages-reservation", titre: "Fiche : réglages, adresse réservée et Ansible", route: "/appareils/atelier-01/reglages?montrer=dhcp,ansible", entier: true, gestes: (page) => clic(page, "Réglages avancés") },
  {
    id: "59d-dialogue-tester-avance", titre: "Tester les disques, réglages avancés", route: "/appareils/atelier-03", hauteur: 1200,
    gestes: async (page) => {
      await action(page, "Tester les disques…");
      await clic(page, "Avancé");
    },
  },

  /* Activité */
  { id: "60-activite", titre: "Activité", route: "/activite", entier: true },
  { id: "61-activite-detail", titre: "Activité, ligne dépliée", route: "/activite", entier: true, gestes: (page) => page.getByRole("button", { name: /Installation de Debian 13\.8, atelier-05/ }).click() },

  { id: "62-activite-un-appareil", titre: "Activité d’un appareil", route: "/activite?appareil=atelier-03&montrer=effacement", entier: true },
  { id: "63-taches-serveur", titre: "Activité : tâches du serveur", route: "/activite/serveur", entier: true },
  { id: "64-tache-echec", titre: "Tâche en échec", route: "/activite/serveur/46", entier: true },
  { id: "65-tache-confirmation", titre: "Tâche qui attend une décision", route: "/activite/serveur/45", entier: true },
  { id: "66-tache-en-cours", titre: "Tâche en cours", route: "/activite/serveur/48", entier: true },
  { id: "67-taches-en-attente", titre: "Tâches, une attend depuis longtemps", route: "/activite/serveur?montrer=tache-lente", entier: true },

  /* Systèmes */
  { id: "70-systemes", titre: "Systèmes sur ce serveur", route: "/systemes", entier: true },
  {
    id: "71-systemes-usages", titre: "Où un système est utilisé", route: "/systemes",
    gestes: async (page) => {
      await clic(page, "Actions pour Debian 13.8");
      await entree(page, "Voir où il est utilisé");
    },
  },
  {
    id: "72-systemes-suppression-bloquee", titre: "Suppression refusée d’un système utilisé", route: "/systemes",
    gestes: async (page) => {
      await clic(page, "Actions pour Debian 13.8");
      await entree(page, "Supprimer…");
    },
  },
  { id: "73-catalogue", titre: "Catalogue", route: "/systemes/catalogue", entier: true },
  { id: "74-catalogue-windows", titre: "Ajouter Windows", route: "/systemes/catalogue?parc=vide", hauteur: 1100, gestes: (page) => clic(page, "Ajouter Windows 11 25H2") },
  { id: "75-catalogue-redhat", titre: "Ajouter Red Hat", route: "/systemes/catalogue", hauteur: 1100, gestes: (page) => clic(page, "Ajouter Red Hat Enterprise Linux 9.9") },
  { id: "76-modeles", titre: "Modèles d’installation", route: "/systemes/modeles", entier: true },
  { id: "77-modeles-creer", titre: "Créer un modèle", route: "/systemes/modeles", hauteur: 1100, gestes: (page) => clic(page, "Créer un modèle") },

  /* Réglages et compte */
  { id: "80-reglages", titre: "Réglages", route: "/reglages", entier: true },
  { id: "81-reglages-dhcp", titre: "Réglages : PXE Tools donne les adresses", route: "/reglages", entier: true, gestes: (page) => page.getByRole("radio", { name: /^PXE Tools/ }).click() },
  { id: "82-reglages-certificat", titre: "Remplacer le certificat", route: "/reglages/acces", hauteur: 1100, gestes: (page) => clic(page, "Remplacer…") },
  { id: "83-reglages-compte-ajout", titre: "Ajouter un compte", route: "/reglages/comptes", hauteur: 1200, gestes: (page) => clic(page, "Ajouter un compte") },
  { id: "84-reglages-reinitialiser", titre: "Réinitialiser PXE Tools", route: "/reglages/danger", gestes: (page) => clic(page, "Réinitialiser…") },
  {
    id: "85-reglages-port-essai", titre: "Essai d’un nouveau port", route: "/reglages/acces", hauteur: 1100,
    gestes: async (page) => {
      await page.getByLabel("Port de la console").fill("8443");
      await clic(page, "Essayer");
    },
  },
  { id: "90-compte", titre: "Mon compte", route: "/compte", entier: true },
  {
    id: "91-compte-jeton", titre: "Jeton créé, à copier", route: "/compte", hauteur: 1100,
    gestes: async (page) => {
      await clic(page, "Créer un jeton");
      await page.getByLabel("Nom du jeton").fill("Sauvegarde");
      await clic(page, "Créer le jeton");
    },
  },

  /* Transverse */
  { id: "95-introuvable", titre: "Page introuvable", route: "/nimporte", entier: true },
  { id: "96-recherche", titre: "Recherche rapide", route: "/appareils", gestes: (page) => page.keyboard.press("Control+k") },
  { id: "97-aide-demarrage", titre: "Aide : démarrer par le réseau", route: "/appareils", gestes: (page) => clic(page, "Comment ça marche ?") },
  { id: "98-notifications", titre: "Notifications", route: "/", gestes: (page) => page.getByRole("button", { name: /^Notifications/ }).click() },
  { id: "99-menu-compte", titre: "Menu du compte", route: "/", gestes: (page) => clic(page, "Mon compte") },
  { id: "100-menu-reduit", titre: "Menu latéral réduit", route: "/appareils?menu=reduit", largeurs: [1440] },
  { id: "101-menu-mobile", titre: "Menu sur téléphone", route: "/", largeurs: [390], gestes: (page) => clic(page, "Ouvrir le menu") },
];
