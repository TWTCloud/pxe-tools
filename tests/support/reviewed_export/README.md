# Candidat local sur Git fichier et SQLite

Depuis la racine du checkout, lancer `python3 -B tests/support/reviewed_export/test_candidate.py`. L’option est à zéro sur chaque nouvelle base. Le test fournit indépendamment deux exemples synthétiques autorisés, sans clé ni authentifiant. La garde worker conserve sa liste de production vide. Le banc appelle la garde typée sur toute la ligne puis écrit une projection minimale. Une validation répétée avant traitement retrouve la même tentative. Un brouillon ou une frappe ne crée aucune tentative. Le dossier de test contient un adaptateur de contrat séparé de la console et de la synchronisation entrante de branche.

| Champ proposé | Usage limité dans le banc |
|---|---|
| name | Identité du modèle et contrôle du propriétaire du chemin |
| distro | Famille Debian explicitement qualifiée |
| codename | Série Trixie qualifiée |
| variant | Forme de modèle attendue par le lecteur |
| network_mode | Valeur générique DHCP |
| partition_mode | Choix générique, sans disque de machine |
| admin_user_login | Nom de compte exclusivement fictif, sans moyen de connexion |
| root_login_mode | Conserve le choix root désactivé |
| ansible_role | Alias base vérifié dans le manifeste et lié au playbook |

Les empreintes de mot de passe, données chiffrées, clés SSH, variables libres, plans personnalisés, identifiants locaux et références d’inventaire restent hors Git. Une nouvelle colonne, une valeur libre ou une valeur différente de l’exemple qualifié bloque la validation avant création du travail sortant. Les valeurs par défaut restantes sont vérifiées sur la ligne complète. Le reçu en base porte origine, SHA du commit, nom, chemin et OID du modèle, du manifeste, du playbook et des trois fichiers des rôles base et smartd. La dépendance est une liste fermée fournie par la revue du jeu synthétique. Le banc n’interprète pas les dépendances Ansible arbitraires.

Le dépôt bare local sert à vérifier une mise à jour conditionnelle de référence. Un index privé part du parent examiné ; le commit est déterministe pour la tentative. Une interruption après création de l’objet laisse le parent visible. Une interruption après avancement de la référence laisse le travail en attente ; sa reprise reconnaît le commit déjà présent et termine la mise à jour SQLite. Une autre tentative avec le même parent et des octets différents reçoit un conflit. Une panne avant commit SQLite de l’import annule ensemble modèle et reçu. L’import explicite lit les objets de la révision demandée même si main a avancé.

Le modèle qualifié et le reçu sont stockés dans une ligne `reviewed_models` distincte des modèles installables. Le validateur historique des modèles Debian exige un moyen d’accès lorsque root est désactivé. Le banc garde le modèle sans identifiant à cet état ; sa promotion dans `presets` demanderait un mécanisme approuvé de liaison locale au moment de provisionner. L’interface, la persistance des validations signées, le backend Git distant, les permissions de publication, le traitement post-OS et la politique des champs par famille requièrent une décision séparée. Le banc n’a pas testé de panne d’alimentation ou de corruption du stockage.
