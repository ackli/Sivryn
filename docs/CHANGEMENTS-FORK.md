# Ce que ce fork change

Ce fork part de [RTBGG/Sivryn](https://github.com/RTBGG/Sivryn) (commit `44ec81d`, après la
version `v0.1.0-alpha.23`). Cette page explique chaque changement et sa raison. Le résumé en
anglais est dans le [CHANGELOG](../CHANGELOG.md), section « Unreleased ».

## À lire avant d'installer

- **Serveur et clients vont ensemble.** Un client d'origine ne peut pas utiliser les
  invitations de ce fork.
- **Compiler l'image du serveur.** `deploy/docker-compose.yml` pointe vers l'image publiée du
  projet d'origine. Il faut donc `docker compose up -d --build`, sinon c'est le serveur
  d'origine qui démarre.
- **Le client se compile aussi depuis les sources.** Les mises à jour automatiques et le bouton
  de téléchargement du site viennent du projet d'origine. Mettre `SIVRYN_DOWNLOAD_REPO=` (vide)
  dans `deploy/.env` retire ce bouton. Pour publier ses propres versions, il faut aussi changer
  `REPO` et `RELEASES_API` dans `apps/desktop/src/updater.rs`.
- **Les invitations créées avant la mise à jour ne marchent plus.** Il faut en recréer.
- **Le premier compte créé devient administrateur de l'instance.** Le créer avant de partager
  l'adresse.

## Invitations

| | Avant | Maintenant |
|---|---|---|
| Pour entrer | le lien seul | le lien et un mot de passe généré |
| Durée | illimitée | 7 jours |
| Utilisations | illimitées | 10 (1 pour une invitation à l'instance) |
| Stockage | code en clair | code en clair, mot de passe haché (SHA-256) |
| Essais ratés | illimités | 20 par adresse IP en 10 minutes |

### Pourquoi un code et un mot de passe

Ils n'ont pas le même rôle :

- **Le code dit de quelle invitation il s'agit.** Il est dans le lien, donc il laisse des traces :
  historique du navigateur, aperçus de lien des messageries, journaux des serveurs traversés.
  Il est traité comme public.
- **Le mot de passe donne le droit d'entrer.** Il n'est jamais dans un lien, et le serveur n'en
  garde qu'une empreinte : une copie de la base de données ne permet pas d'entrer.

### Limites connues

- Le mot de passe ne protège d'un lien intercepté que s'il est envoyé **par un autre moyen**. Dans
  le même message que le lien, il n'apporte presque rien de plus qu'un lien à usage limité.
- L'ancien code était déjà trop long pour être deviné en pratique. Les gains les plus nets sont
  l'expiration, le nombre d'utilisations et le secret haché.
- Qui a les deux peut entrer jusqu'à l'expiration : une invitation n'est liée à personne.
- Une invitation ne peut pas encore être annulée avant son expiration.
- Le lien seul montre le nom du serveur et son nombre de membres.

Code : `crates/sivryn-server/src/routes/invites.rs`, `limit.rs`, migration `0007`.

## Comptes et connexion

- Les échecs de connexion comptent dans la même limite par adresse IP.
- Le temps de réponse ne révèle plus si un nom d'utilisateur existe.
- Derrière un autre proxy que Caddy, celui-ci doit transmettre l'adresse du client dans
  `X-Forwarded-For`.

## Appels et réseau

- **Tous les salons vocaux sont chiffrés de bout en bout.** Avant, seuls les messages privés et
  les groupes l'étaient. La migration l'active aussi pour les salons existants.
- **Correction du changement de clé pendant un appel.** La nouvelle clé allait dans un
  emplacement que LiveKit n'utilise pas pour chiffrer : une personne arrivée après le changement
  n'entendait pas les autres. L'exemple `crates/sivryn-media/examples/e2ee.rs` le vérifie sur un
  vrai serveur LiveKit : la bonne clé entend, une mauvaise n'entend rien.
- **Le jeton d'entrée dans un appel dure 2 minutes** au lieu de 10, pour qu'une personne exclue ne
  puisse pas s'en resservir longtemps.
- **Le client refuse les adresses non chiffrées** (`http://`, `ws://`), sauf sur le même ordinateur.
  Un test sur un réseau local demande donc du HTTPS.
- **Ports publics :** 80, 443, `7881/tcp` et `7882/udp`. L'API d'administration de LiveKit n'est
  plus exposée par Caddy, et la base de données est sur un réseau interne.
- Le serveur refuse de démarrer avec les secrets d'exemple.

## GIF

- Bouton **GIF** à côté des emoji : tendances et recherche GIPHY.
- **Favoris :** une étoile sur chaque GIF, dans la recherche et dans les messages, et un onglet
  dédié. Seuls les liens sont gardés, sur l'ordinateur et non sur le compte.
- **Clé nécessaire :** `SIVRYN_GIPHY_API_KEY` dans `deploy/.env`, à créer sur
  [developers.giphy.com](https://developers.giphy.com). Une clé de départ permet 100 appels par
  heure pour toute l'instance. Les personnes connectées peuvent retrouver cette clé, car GIPHY
  demande que chaque client l'appelle directement.
- **Vie privée :** le lien du GIF voyage dans le message chiffré, mais GIPHY voit l'adresse IP de
  ceux qui l'affichent. Le réglage « Load GIFs automatically » permet de ne charger qu'au clic.
- Seules les adresses des serveurs de médias de GIPHY sont chargées : un message ne peut pas faire
  contacter un autre serveur en se faisant passer pour un GIF.

## Tester en local

`deploy/docker-compose.local.yml` et `deploy/livekit.local.yaml` lancent une instance de test sur
`http://127.0.0.1:8080`, sans domaine ni HTTPS.
Il faut d'abord un fichier `deploy/.env`, que `deploy/setup.sh` crée avec des secrets aléatoires :

```sh
cd deploy
docker compose -f docker-compose.yml -f docker-compose.local.yml up -d --build
```
