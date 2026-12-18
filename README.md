# Audio Profils pour Windows

Petit exécutable Rust pour basculer la **sortie audio** et le **micro** Windows ensemble. Aucun service en arrière-plan, aucune collecte de données.

## Utilisation

- Compiler avec `cargo build --release --locked` sous Windows. L’exécutable est dans `target/release/audio-profils.exe`.
- Ouvrir l’exécutable, choisir **n**, nommer le profil puis sélectionner une sortie et une entrée. L’enregistrement ne modifie aucun réglage.
- Relancer l’exécutable et choisir le numéro du profil. Depuis un raccourci Windows ou une autre application : `audio-profils.exe apply "Bureau"`.
- Tester sans changer le son : `audio-profils.exe preview "Bureau"`. Les commandes `devices` et `profiles` listent les options.

Les profils sont stockés uniquement dans `%LOCALAPPDATA%/Audio-Profils/profiles.json`. Ils contiennent les identifiants locaux des périphériques : ne publiez pas ce fichier. Un périphérique absent bloque le profil avant toute modification. Le programme vérifie les valeurs retournées par Windows et tente de restaurer les valeurs précédentes en cas d’échec ; Windows ne propose pas de transaction atomique pour ces opérations.

## Écrans, logiciels et limites

Une sortie HDMI ou DisplayPort disponible est sélectionnable comme n’importe quelle sortie. Un profil peut être dédié à chaque écran, mais un seul profil système s’applique à la fois. Windows reconnaît des valeurs par défaut par rôle et par entrée/sortie, pas par fenêtre ou écran. Les applications configurées sur une sortie précise peuvent conserver leur propre routage. Ce petit outil ne modifie ni le volume, ni les pistes, ni les choix propres à chaque application.

La lecture utilise l’API officielle Windows [MMDevice](https://learn.microsoft.com/fr-fr/windows/win32/api/mmdeviceapi/nf-mmdeviceapi-immdeviceenumerator-getdefaultaudioendpoint). L’écriture s’appuie sur l’interface COM non documentée IPolicyConfig, susceptible de changer dans une future version de Windows. Pour une intégration dans un lanceur, appeler l’exécutable plutôt que recopier la couche COM.

`cargo test --locked` teste le format des profils et la sélection locale, sans toucher aux réglages Windows.

## Validation GitHub

Pour chaque pull request (PR), GitHub exécute les tests Rust et compile le projet sous Windows sans modifier les réglages audio de la machine.

## Prévoir et vérifier les réglages

`audio-profils preview NOM` affiche, sans les modifier, les six routes Windows : sortie et entrée pour général, multimédia et communications. Les noms sont affichés plutôt que les identifiants techniques. Un périphérique manquant ou une route illisible bloque l'appli avant modification. La commande `apply` vérifie les changements ; en cas d'échec elle relit chaque route restaurée et nomme celles dont la restauration n'a pas pu être confirmée. Les modifications de profils sont sérialisées entre plusieurs instances.
