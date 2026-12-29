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

const etatInit = (id, titre, route, options = {}) => ({ id, titre, route: `/init/${route}`, entier: true, ...options });
const deplier = (page, nom) => page.getByRole("button", { name: nom }).click();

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

// Un clic plus bas fait défiler la page : la capture entière repart du haut.
const haut = (page) => page.evaluate(() => document.querySelectorAll("*").forEach((e) => (e.scrollTop = 0)));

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
  { id: "70a-systemes-transferts", titre: "Systèmes : attente, préparation, échecs et fichiers manquants", route: "/systemes?montrer=transferts", entier: true },
  { id: "70b-systemes-service-echec", titre: "Systèmes : préparation du système de service échouée", route: "/systemes?montrer=service-echec", entier: true },
  {
    id: "71a-systemes-editions", titre: "Éditions d’un fichier Windows", route: "/systemes",
    gestes: async (page) => {
      await clic(page, "Actions pour Windows 11 25H2");
      await entree(page, "Voir les éditions");
    },
  },
  {
    id: "72a-systemes-dernier-secours", titre: "Dernier Debian de secours : désactivation refusée", route: "/systemes?parc=vide&montrer=alpine",
    gestes: async (page) => {
      await clic(page, "Actions pour Debian 13.8");
      await entree(page, "Désactiver");
    },
  },
  {
    id: "72b-systemes-dossier-import", titre: "Changer le dossier d’import", route: "/systemes", hauteur: 1000,
    gestes: async (page) => {
      await clic(page, "Changer…");
      await clic(page, "/mnt");
      await clic(page, "stockage");
      await clic(page, "Créer un dossier ici");
      await page.getByLabel("Nom du nouveau dossier").fill("systemes");
    },
  },
  { id: "73-catalogue", titre: "Catalogue", route: "/systemes/catalogue", entier: true },
  {
    id: "73a-catalogue-versions", titre: "Catalogue : versions archivées et de test", route: "/systemes/catalogue", entier: true,
    gestes: async (page) => {
      await clic(page, "Autres versions de Debian");
      await clic(page, "Afficher les 3 versions archivées");
    },
  },
  {
    id: "73b-catalogue-selection", titre: "Catalogue : plusieurs systèmes à la fois", route: "/systemes/catalogue", entier: true,
    gestes: async (page) => {
      await clic(page, "Choisir plusieurs systèmes");
      await page.getByRole("checkbox", { name: "Choisir Fedora Server 44" }).click();
      await page.getByRole("checkbox", { name: "Choisir Rocky Linux 10" }).click();
    },
  },
  { id: "73c-catalogue-proxmox-port", titre: "Catalogue : Proxmox VE à préparer de nouveau", route: "/systemes/catalogue?montrer=proxmox-port", entier: true },
  {
    id: "73d-catalogue-arm", titre: "Catalogue pour les appareils ARM", route: "/systemes/catalogue", entier: true,
    gestes: (page) => choisirDansListe(page, "Processeur des appareils", "ARM 64 bits"),
  },
  { id: "74-catalogue-windows", titre: "Ajouter Windows", route: "/systemes/catalogue?parc=vide", hauteur: 1100, gestes: (page) => clic(page, "Ajouter Windows 11 25H2") },
  {
    id: "74a-catalogue-windows-lien", titre: "Ajouter Windows par un lien de Microsoft", route: "/systemes/catalogue?parc=vide", hauteur: 1100,
    gestes: async (page) => {
      await clic(page, "Ajouter Windows 11 25H2");
      await page.getByRole("radio", { name: "J’ai le lien donné par Microsoft" }).click();
    },
  },
  {
    id: "74b-catalogue-windows-winpe", titre: "Ajouter une archive WinPE", route: "/systemes/catalogue?parc=vide", hauteur: 1300,
    gestes: async (page) => {
      await clic(page, "Ajouter Windows 11 25H2");
      await clic(page, "Mon fichier n’est pas un ISO");
      await choisirDansListe(page, "Type de fichier", "Archive WinPE");
    },
  },
  {
    id: "74c-catalogue-windows-envoi", titre: "Envoi d’un fichier depuis le navigateur", route: "/systemes/catalogue?parc=vide", apres: 2500,
    gestes: async (page) => {
      await clic(page, "Ajouter Windows 11 25H2");
      await page.getByRole("button", { name: "Choisir le fichier" }).click();
      await clic(page, "Envoyer");
    },
  },
  {
    id: "74d-catalogue-windows-serveur", titre: "Ajouter Windows Server d’évaluation", route: "/systemes/catalogue", hauteur: 1000,
    gestes: async (page) => {
      await clic(page, "Autres versions de Windows");
      await clic(page, "Ajouter Windows Server 2025");
    },
  },
  { id: "75-catalogue-redhat", titre: "Ajouter Red Hat", route: "/systemes/catalogue", hauteur: 1100, gestes: (page) => clic(page, "Ajouter Red Hat Enterprise Linux 9.9") },
  {
    id: "75a-catalogue-redhat-lien", titre: "Ajouter un autre DVD Red Hat par un lien", route: "/systemes/catalogue", hauteur: 1100,
    gestes: async (page) => {
      await clic(page, "Ajouter Red Hat Enterprise Linux 9.9");
      await page.getByRole("radio", { name: /derrière un lien/ }).click();
      await choisirDansListe(page, "DVD", "Un autre DVD de Red Hat 9");
    },
  },
  { id: "76-modeles", titre: "Modèles d’installation", route: "/systemes/modeles", entier: true },
  { id: "76a-modeles-alertes", titre: "Modèles : conflit Git, image absente, sur mesure, ancien format", route: "/systemes/modeles?montrer=git-conflit,modele-ancien,sur-mesure,modele-historique", entier: true },
  { id: "76b-modeles-pages", titre: "Modèles : plus de 50, en pages", route: "/systemes/modeles?montrer=modeles-nombreux", entier: true, largeurs: [1440] },
  {
    id: "76c-modeles-importer", titre: "Importer un modèle", route: "/systemes/modeles", hauteur: 1000,
    gestes: async (page) => {
      await clic(page, "Importer");
      await entree(page, "Depuis un fichier (JSON)…");
      await page.getByLabel("Contenu du modèle (JSON)").fill('{\n  "name": "Serveur standard",\n  "distro": "debian",\n  "version": "Debian 13",\n  "admin_user_login": "atelier"\n}');
    },
  },
  {
    id: "76d-modeles-suppression-bloquee", titre: "Suppression refusée d’un modèle d’ancien format", route: "/systemes/modeles?montrer=modele-historique",
    gestes: async (page) => {
      await page.getByRole("button", { name: "Actions pour Serveur de 2024" }).click();
      await entree(page, "Supprimer…");
    },
  },
  { id: "76e-modeles-menu-importer", titre: "Modèles : importer ou synchroniser depuis Git", route: "/systemes/modeles", gestes: (page) => clic(page, "Importer") },
  { id: "76f-modeles-menu-ligne", titre: "Actions sur un modèle, dont publier dans Git", route: "/systemes/modeles", gestes: (page) => clic(page, "Actions pour Serveur standard") },
  {
    id: "76g-modeles-dupliquer", titre: "Dupliquer un modèle sous un autre nom", route: "/systemes/modeles",
    gestes: async (page) => {
      await clic(page, "Actions pour Serveur standard");
      await entree(page, "Dupliquer…");
    },
  },
  { id: "77-modeles-creer", titre: "Créer un modèle", route: "/systemes/modeles", hauteur: 1100, gestes: (page) => clic(page, "Créer un modèle") },
  {
    id: "77a-modeles-creer-windows", titre: "Créer un modèle Windows : édition importée", route: "/systemes/modeles?creer=windows",
    gestes: (page) => page.getByRole("combobox", { name: "Édition" }).click(),
  },
  {
    id: "77b-modeles-creer-proxmox", titre: "Créer un modèle Proxmox VE", route: "/systemes/modeles", hauteur: 1100,
    gestes: async (page) => {
      await clic(page, "Créer un modèle");
      await choisirDansListe(page, "Système", "Proxmox VE");
    },
  },

  /* Un modèle */
  { id: "78-modele", titre: "Un modèle : ce qu’il fera", route: "/systemes/modeles/standard", entier: true },
  { id: "78a-modele-sans-image", titre: "Un modèle sans image prête", route: "/systemes/modeles/ancien?montrer=modele-ancien", entier: true },
  { id: "78b-modele-conflit-git", titre: "Un modèle changé ici et dans Git", route: "/systemes/modeles/standard?montrer=git-conflit", entier: true },
  {
    id: "78c-modele-exporter", titre: "Exporter un modèle, sans secret", route: "/systemes/modeles/standard",
    gestes: async (page) => {
      await clic(page, "Actions");
      await entree(page, "Exporter (JSON)…");
    },
  },
  { id: "78d-modele-general", titre: "Modèle : nom et système", route: "/systemes/modeles/standard/general", entier: true },
  { id: "78e-modele-compte", titre: "Modèle : compte et accès", route: "/systemes/modeles/standard/compte", entier: true, gestes: async (page) => { await page.getByRole("switch", { name: "Autoriser le compte root" }).click(); await haut(page); } },
  { id: "78f-modele-langue", titre: "Modèle : langue, clavier et heure", route: "/systemes/modeles/plusieurs-disques/langue?montrer=sur-mesure", entier: true },
  { id: "78g-modele-logiciels", titre: "Modèle : logiciels, miroir et dépôts", route: "/systemes/modeles/standard/logiciels", entier: true },
  { id: "78h-modele-demarrage", titre: "Modèle : GRUB et fin d’installation", route: "/systemes/modeles/standard/demarrage", entier: true },
  { id: "78i-modele-playbook", titre: "Modèle : playbook du dépôt validé", route: "/systemes/modeles/standard/ansible?montrer=ansible", entier: true },
  { id: "78j-modele-playbook-attente", titre: "Modèle : dépôt des playbooks pas encore validé", route: "/systemes/modeles/standard/ansible?montrer=playbook-attente", entier: true, largeurs: [1440] },
  { id: "78k-modele-json", titre: "Modèle : données brutes", route: "/systemes/modeles/plusieurs-disques/json?montrer=sur-mesure", entier: true },
  { id: "78l-modele-ancien-format", titre: "Un modèle d’ancien format, en lecture seule", route: "/systemes/modeles/historique?montrer=modele-historique", entier: true },
  { id: "78m-modele-windows", titre: "Un modèle Windows : une édition, rien d’autre", route: "/systemes/modeles/poste/general", entier: true },
  { id: "79-modele-disques", titre: "Modèle : un disque entier", route: "/systemes/modeles/standard/disques", entier: true },
  { id: "79a-modele-disques-recette", titre: "Modèle : disques sur mesure et volume réuni (LVM)", route: "/systemes/modeles/plusieurs-disques/disques?montrer=sur-mesure", entier: true },
  {
    id: "79b-modele-partition", titre: "Régler une partition", route: "/systemes/modeles/plusieurs-disques/disques?montrer=sur-mesure", hauteur: 1150,
    gestes: async (page) => {
      await page.getByRole("button", { name: /^Lancement de Debian/ }).click();
      await clic(page, "Avancé");
    },
  },
  {
    id: "79c-modele-disque", titre: "Régler un disque, d’après un appareil de référence", route: "/systemes/modeles/standard/disques",
    gestes: async (page) => {
      await page.getByRole("radio", { name: /^Sur mesure/ }).click();
      await choisirDansListe(page, "Appareil de référence (facultatif)", "atelier-03");
      await clic(page, "Régler le disque /dev/sda");
    },
  },
  {
    id: "79d-modele-disques-refus", titre: "Disques à corriger avant d’enregistrer", route: "/systemes/modeles/standard/disques", entier: true,
    gestes: async (page) => {
      await page.getByRole("radio", { name: /^Sur mesure/ }).click();
      await page.getByRole("button", { name: /^Lancement de Debian/ }).click();
      await clic(page, "Avancé");
      await clic(page, "Retirer cette partition");
      await clic(page, "Enregistrer");
      await haut(page);
    },
  },
  {
    id: "79e-modele-raid", titre: "Réunir deux disques en RAID", route: "/systemes/modeles/plusieurs-disques/disques?montrer=sur-mesure", hauteur: 1100,
    gestes: async (page) => {
      for (const rang of [0, 1]) {
        await page.getByRole("button", { name: /^Part d’un volume réuni/ }).first().click();
        await choisirDansListe(page, "Usage", "Part d’un groupe RAID");
        await clic(page, "Appliquer");
      }
      await clic(page, "Réunir des disques");
      await clic(page, "Ajouter un groupe RAID");
    },
  },
  { id: "79f-modele-reseau", titre: "Modèle : réseau carte par carte", route: "/systemes/modeles/plusieurs-disques/reseau?montrer=sur-mesure", entier: true },
  {
    id: "79g-modele-reseau-vlan", titre: "Régler une carte : réseau virtuel (VLAN)", route: "/systemes/modeles/plusieurs-disques/reseau?montrer=sur-mesure", hauteur: 1000,
    gestes: async (page) => {
      await page.getByRole("button", { name: /^Carte 2/ }).click();
      await choisirDansListe(page, "Adresse IPv4", "Automatique (DHCP)");
      await clic(page, "Réseau virtuel et cartes réunies");
      await page.getByLabel(/VLAN/).fill("120");
    },
  },
  {
    id: "79h-modele-reseau-agregation", titre: "Réunir des cartes réseau (agrégation)", route: "/systemes/modeles/plusieurs-disques/reseau?montrer=sur-mesure", hauteur: 1200,
    gestes: async (page) => {
      await page.getByRole("button", { name: /^Carte 2/ }).click();
      await clic(page, "Réseau virtuel et cartes réunies");
      await page.getByLabel(/^Réunir avec/).fill("bond0");
      await page.getByRole("checkbox", { name: "Cette carte porte l’adresse du groupe" }).click();
    },
  },
  {
    id: "79i-modele-reseau-fixe", titre: "Modèle : une adresse fixe à compléter", route: "/systemes/modeles/standard/reseau", entier: true,
    gestes: async (page) => {
      await page.getByRole("radio", { name: /^Une adresse fixe/ }).click();
      await page.getByLabel("Adresse", { exact: true }).fill("192.0.2.40");
      await page.getByLabel("Passerelle").fill("198.51.100.1");
    },
  },

  /* Réglages et compte */
  { id: "80-reglages", titre: "Réglages", route: "/reglages", entier: true },
  { id: "81-reglages-dhcp", titre: "Réglages : TWT Deploy donne les adresses", route: "/reglages", entier: true, gestes: (page) => page.getByRole("radio", { name: /^TWT Deploy/ }).click() },
  { id: "82-reglages-certificat", titre: "Remplacer le certificat", route: "/reglages/acces", hauteur: 1100, gestes: (page) => clic(page, "Remplacer…") },
  { id: "83-reglages-compte-ajout", titre: "Ajouter un compte", route: "/reglages/comptes", hauteur: 1200, gestes: (page) => clic(page, "Ajouter un compte") },
  { id: "84-reglages-reinitialiser", titre: "Réinitialiser TWT Deploy", route: "/reglages/danger", gestes: (page) => clic(page, "Réinitialiser…") },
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

  /* Premier démarrage */
  etatInit("110-demarrage-code", "Premier démarrage : code à saisir", "code"),
  etatInit("111-demarrage-code-lien", "Code repris du lien d’installation", "code?etat=lien"),
  etatInit("112-demarrage-code-docker", "Code, serveur dans un conteneur", "code?etat=conteneur"),
  etatInit("113-demarrage-code-refuse", "Code refusé", "code?etat=refuse"),
  etatInit("114-demarrage-code-attente", "Trop d’essais, attente avant le suivant", "code?etat=attente"),
  etatInit("115-demarrage-code-redemande", "Code redemandé au bout de 15 minutes", "code?etat=expire"),
  etatInit("116-demarrage-occupe", "Configuration ou mise à jour déjà en cours", "code?etat=occupe"),
  etatInit("120-demarrage-maj-recherche", "Recherche d’une mise à jour", "mise-a-jour?etat=recherche"),
  etatInit("121-demarrage-maj-proposee", "Mise à jour proposée", "mise-a-jour"),
  etatInit("122-demarrage-maj-docker", "Mise à jour proposée, avec Docker", "mise-a-jour?etat=docker"),
  etatInit("123-demarrage-maj-telechargement", "Mise à jour : téléchargement", "mise-a-jour?etat=telechargement"),
  etatInit("124-demarrage-maj-reconnexion", "Mise à jour : la console redémarre", "mise-a-jour?etat=reconnexion"),
  etatInit("125-demarrage-maj-nouveau-code", "Mise à jour terminée, nouveau code", "code?etat=mis-a-jour"),
  etatInit("126-demarrage-maj-indisponible", "Recherche de mise à jour impossible", "mise-a-jour?etat=indisponible"),
  etatInit("127-demarrage-maj-echec", "Mise à jour échouée", "mise-a-jour?etat=echec"),
  etatInit("128-demarrage-maj-occupe", "Mise à jour : serveur occupé", "mise-a-jour?etat=occupe"),
  etatInit("129-demarrage-maj-muette", "Mise à jour : la console ne revient pas", "mise-a-jour?etat=muette"),
  etatInit("130-demarrage-compte", "Création du compte administrateur", "compte"),
  etatInit("131-demarrage-compte-erreurs", "Compte : champs à corriger", "compte", {
    gestes: async (page) => {
      await page.getByRole("textbox", { name: "Identifiant" }).fill("admin:1");
      await clic(page, "Créer le compte");
    },
  }),
  etatInit("132-demarrage-usage", "Choix de l’usage", "usage"),
  etatInit("133-demarrage-reprise", "Reprise après une interruption", "usage?etat=reprise"),
  etatInit("134-demarrage-usage-sans-pxe", "Choix de l’usage, avec l’usage sans PXE (à venir)", "usage?etat=distance"),
  etatInit("140-demarrage-reseau", "Réseau : la box donne les adresses", "reseau"),
  etatInit("141-demarrage-reseau-dhcp-regle", "Réseau : DHCP déjà réglé pour le PXE", "reseau", { gestes: (page) => page.getByRole("radio", { name: /^Un serveur DHCP/ }).click() }),
  etatInit("142-demarrage-reseau-dhcp", "Réseau : TWT Deploy donne les adresses", "reseau", { gestes: (page) => page.getByRole("radio", { name: /^TWT Deploy/ }).click() }),
  etatInit("143-demarrage-reseau-dhcp-erreurs", "Réseau : plage à corriger", "reseau", {
    gestes: async (page) => {
      await page.getByRole("radio", { name: /^TWT Deploy/ }).click();
      await page.getByLabel("Dernière adresse à donner").fill("192.0.2.50");
      await clic(page, "Continuer");
    },
  }),
  etatInit("144-demarrage-reseau-adresse-variable", "Réseau : le serveur n’a pas d’adresse fixe", "reseau?etat=adresse-variable"),
  etatInit("145-demarrage-reseau-prises", "Réseau : plusieurs prises", "reseau?etat=prises"),
  etatInit("146-demarrage-reseau-sans-prise", "Réseau : aucune prise utilisable", "reseau?etat=sans-prise"),
  etatInit("147-demarrage-reseau-avance", "Réseau : limiter à une partie du réseau", "reseau", { gestes: (page) => deplier(page, "Limiter à une partie du réseau") }),
  etatInit("148-demarrage-reseau-muet", "Réseau : le serveur ne répond pas", "reseau?etat=muet"),
  etatInit("149-demarrage-reseau-change", "Réseau : l’adresse du serveur a changé", "reseau?etat=change"),
  etatInit("150-demarrage-verification", "Vérification avant d’appliquer", "verification"),
  etatInit("151-demarrage-verification-avance", "Vérification : options avancées", "verification", { gestes: (page) => deplier(page, /^Options avancées/) }),
  etatInit("152-demarrage-verification-change", "Vérification : réglages changés entre-temps", "verification?etat=change"),
  etatInit("153-demarrage-verification-decouvrir", "Vérification sans le réseau", "usage", { gestes: (page) => page.getByRole("button", { name: /^Découvrir la console/ }).click() }),
  etatInit("154-demarrage-dossier-iso", "Choix du dossier des ISO", "verification", {
    entier: false,
    gestes: async (page) => {
      await deplier(page, /^Options avancées/);
      await clic(page, "Changer…");
    },
  }),
  etatInit("155-demarrage-git", "Modèles depuis Git", "modeles"),
  etatInit("156-demarrage-git-trouve", "Modèles depuis Git : dépôt vérifié", "modeles", {
    gestes: async (page) => {
      await page.getByLabel("Adresse du dépôt").fill("https://git.exemple.test/equipe/modeles.git");
      await clic(page, "Vérifier le dépôt");
    },
    apres: 2000,
  }),
  etatInit("157-demarrage-git-prive", "Modèles depuis Git : dépôt inaccessible", "modeles?etat=prive"),
  etatInit("158-demarrage-git-plusieurs", "Modèles depuis Git : plusieurs profils", "modeles?etat=plusieurs"),
  etatInit("159-demarrage-git-aucun", "Modèles depuis Git : aucun profil", "modeles?etat=aucun"),
  { id: "160-arrivee", titre: "Arrivée dans la console, serveur en préparation", route: "/?parc=vide&montrer=arrivee", entier: true },
  { id: "161-arrivee-echec", titre: "Arrivée : préparation interrompue", route: "/?parc=vide&montrer=arrivee-echec", entier: true },
  { id: "162-arrivee-sans-reseau", titre: "Arrivée sans démarrage par le réseau", route: "/?parc=vide&montrer=reseau-coupe", entier: true },
  etatInit("165-reinitialisation", "Réinitialisation en cours", "reinitialisation"),
  etatInit("166-reinitialisation-reconnexion", "Réinitialisation : la console redémarre", "reinitialisation?etat=reconnexion"),
  etatInit("167-reinitialisation-interrompue", "Réinitialisation interrompue", "reinitialisation?etat=interrompue"),
  etatInit("168-reinitialisation-reseau-actif", "Réinitialisation interrompue, réseau encore actif", "reinitialisation?etat=reseau-actif"),

  /* Connexion */
  { id: "170-connexion", titre: "Connexion", route: "/connexion" },
  { id: "171-connexion-refusee", titre: "Identifiants refusés", route: "/connexion?etat=refuse" },
  { id: "172-connexion-limite", titre: "Trop d’essais de connexion", route: "/connexion?etat=limite" },
  { id: "173-connexion-inactivite", titre: "Déconnexion après inactivité", route: "/connexion?etat=inactivite" },
  { id: "174-connexion-duree", titre: "Session arrivée à sa durée maximale", route: "/connexion?etat=duree" },
  { id: "175-connexion-inachevee", titre: "Configuration à terminer", route: "/connexion?etat=inachevee" },
  { id: "176-connexion-indisponible", titre: "Connexion indisponible", route: "/connexion?etat=occupe" },
  { id: "180-connexion-annuaire", titre: "Connexion par annuaire ou mot de passe", route: "/connexion?etat=annuaire" },
  { id: "181-connexion-deux-annuaires", titre: "Connexion avec deux annuaires", route: "/connexion?etat=deux" },
  { id: "182-connexion-secours", titre: "Annuaire seul, compte de secours ouvert", route: "/connexion?etat=secours", gestes: (page) => clic(page, "Compte de secours") },
  { id: "183-connexion-groupes", titre: "Compte géré par l’annuaire", route: "/connexion?etat=groupes", entier: true },
  { id: "184-connexion-annuaire-en-panne", titre: "Réglages de l’annuaire invalides", route: "/connexion?etat=reglages", entier: true },
  { id: "185-connexion-passage", titre: "Retour de l’annuaire", route: "/connexion?etat=passage" },
  { id: "186-connexion-proxy", titre: "Connexion par un portail", route: "/connexion?etat=proxy" },
  { id: "187-connexion-acces", titre: "Accès à demander", route: "/connexion/acces" },
  { id: "188-connexion-echec-injoignable", titre: "Connexion impossible : annuaire injoignable", route: "/connexion/echec?etat=injoignable" },
  { id: "189-connexion-echec-desactive", titre: "Connexion impossible : compte désactivé", route: "/connexion/echec?etat=desactive" },

  /* Nouveau port */
  { id: "190-port-confirmer", titre: "Nouveau port à confirmer", route: "/nouveau-port" },
  { id: "191-port-confirme", titre: "Nouveau port confirmé", route: "/nouveau-port?etat=confirme" },
  { id: "192-port-termine", titre: "Essai de port terminé", route: "/nouveau-port?etat=termine" },
  { id: "193-port-proxmox", titre: "Nouveau port : installation en cours", route: "/nouveau-port?etat=proxmox" },
  { id: "194-port-echec", titre: "Nouveau port : enregistrement échoué", route: "/nouveau-port?etat=echec" },
  { id: "195-port-autre", titre: "Essai lancé par un autre administrateur", route: "/nouveau-port?etat=autre" },
  {
    id: "196-reglages-port-occupe", titre: "Réglages : port impossible à ouvrir", route: "/reglages/acces?montrer=port-occupe", hauteur: 1100,
    gestes: async (page) => {
      await page.getByLabel("Port de la console").fill("8443");
      await clic(page, "Essayer");
    },
  },
  { id: "197-reglages-port-proxy", titre: "Réglages : console ouverte par un proxy", route: "/reglages/acces?montrer=console-proxy", hauteur: 1100 },
];
