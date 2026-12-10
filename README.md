# Ultimate Power Sync

Allume les écrans en DDC/CI au démarrage du PC, les éteint à l'arrêt, et prévient Home Assistant.

## Fonctionnement

- **Service Windows** `UltimatePowerSync`, démarrage automatique (non différé), compte SYSTEM.
  - Au démarrage du service (boot) : allumage des écrans cochés « Démarrage ».
  - `PRESHUTDOWN` (uniquement arrêt / redémarrage, **jamais** à la fermeture de session) : extinction des écrans cochés « Arrêt ».
  - Option : veille / hibernation → extinction, reprise → allumage.
- Le service est isolé de l'affichage (session 0). Il relance donc l'exe (`--helper on|off`) en SYSTEM dans la session console (écran de connexion ou session ouverte) pour envoyer les commandes DDC/CI.
- Commande VCP `0xD6` envoyée directement via `dxva2.dll`, sans lecture des capabilities, et un thread par écran.
- Home Assistant est notifié en parallèle des écrans. Au boot, le webhook est réessayé jusqu'à ce que le réseau réponde.

Fichiers :
- exe installé : `C:\Program Files\UltimatePowerSync\ultimate-power-sync.exe`
- config : `C:\ProgramData\UltimatePowerSync\config.toml`
- journal : `C:\ProgramData\UltimatePowerSync\log.txt`

## Installation

1. `cargo build --release`
2. Lancer `target\release\ultimate-power-sync.exe` (sans argument) : l'interface s'ouvre.
3. Cocher les écrans, régler le mode compatibilité, renseigner Home Assistant, puis **Enregistrer**.
4. **Installer le service** (fenêtre UAC). L'exe est copié dans Program Files.
5. Si le démarrage rapide de Windows est actif, le désactiver (bouton dans l'interface), sinon « Arrêter » est vu comme une hibernation.
6. Supprimer les anciens scripts ControlMyMonitor (démarrage et fermeture de session).

Après une modification du code, recompiler puis cliquer **Réinstaller / mettre à jour**.

## Interface

Lancée sans argument. 5 pages :

- **Écrans** : disposition réelle des écrans (position et résolution Windows), état allumé / veille / éteint lu en DDC/CI, bouton *Identifier* (grand numéro affiché 3 s sur chaque écran), tests ON/OFF, automatisation et méthode d'extinction de l'écran sélectionné, écrans hors ligne.
- **Séquences** : ce que fait le service au démarrage et à l'arrêt, écran par écran, plus les réglages de détection et de délai.
- **Home Assistant** : URL, webhook, tentatives, tests, aperçu de la requête et automatisation YAML à copier.
- **Service** : installation, état, démarrage rapide de Windows, fichiers.
- **Journal** : contenu de `log.txt`, actualisé en direct.

Les modifications ne sont écrites qu'à l'enregistrement (barre en bas, ou `Ctrl+S`) ; *Annuler* revient à la dernière configuration enregistrée.

## Ligne de commande

```
ultimate-power-sync.exe                interface
ultimate-power-sync.exe --on           allume (écrans cochés « Démarrage ») + Home Assistant
ultimate-power-sync.exe --off          éteint (écrans cochés « Arrêt ») + Home Assistant
          --no-ha                      sans Home Assistant
          --all                        tous les écrans configurés
ultimate-power-sync.exe --list         écrans détectés (nom, identifiant)
ultimate-power-sync.exe --install      installe le service (admin)
ultimate-power-sync.exe --uninstall    désinstalle le service (admin)
```

## Options

| Option | Rôle |
|---|---|
| Mode « 4 puis 5 » : pause entre le 4 et le 5 (ms) | Pause entre le `4` et le `5` envoyés à un **même** écran. Visible seulement si un écran utilise ce mode. Les écrans différents sont toujours traités en même temps. |
| Au démarrage du PC : temps max. laissé à Windows pour détecter les écrans (s) | Windows peut détecter les écrans quelques secondes après le lancement du service. L'application les cherche toutes les 250 ms et allume chacun dès qu'il apparaît ; passé ce temps, elle abandonne pour les écrans manquants. Ce n'est pas un délai ajouté. |
| Webhook à l'allumage : nombre d'essais max. | Au-delà, on abandonne (HA éteint, réseau absent…). |
| Webhook : pause entre deux essais (s) | Chaque essai a en plus un délai d'expiration de 3 s. |

À l'arrêt, le webhook est tenté 2 fois au plus (1 fois en veille) pour ne pas retarder Windows.

La configuration est relue à chaque événement : une valeur enregistrée est prise en compte sans réinstaller le service.

## Valeurs DDC/CI (VCP 0xD6)

| Valeur | Effet |
|---|---|
| 1 | Allumé |
| 4 | Veille (DPM off) |
| 5 | Extinction complète |

Mode d'extinction, par écran :

| Mode | Envoi |
|---|---|
| Standard | `5` |
| Compatibilité 1 | `4` puis `5` |
| Compatibilité 2 | `4` seul — pour les écrans où `4` éteint déjà et où `5` les bloque (il faut alors les débrancher) |

## Home Assistant

Le PC envoie `POST http://<ha>:8123/api/webhook/<id>` avec :

```json
{ "state": "on", "source": "boot", "host": "NOM-DU-PC" }
```

`state` : `on` / `off`. `source` : `boot`, `shutdown`, `suspend`, `resume`, `manual`, `test`.

Exemple d'automatisation (remplacer `media_player.denon` par l'entité HEOS / Denon) :

```yaml
alias: PC -> Denon
mode: queued
triggers:
  - trigger: webhook
    webhook_id: pc-power
    allowed_methods: [POST]
    local_only: true
actions:
  - choose:
      - conditions: "{{ trigger.json.state == 'on' }}"
        sequence:
          - action: media_player.turn_on
            target: { entity_id: media_player.denon }
      - conditions: "{{ trigger.json.state == 'off' }}"
        sequence:
          - action: media_player.turn_off
            target: { entity_id: media_player.denon }
```

Pour avoir aussi l'état du PC dans HA (facultatif), un capteur binaire déclenché par le même webhook dans `configuration.yaml` :

```yaml
template:
  - triggers:
      - trigger: webhook
        webhook_id: pc-power
        local_only: true
    binary_sensor:
      - name: PC allumé
        state: "{{ trigger.json.state == 'on' }}"
        device_class: power
```

> Un `webhook_id` ne peut être utilisé que par **un seul** déclencheur dans HA. Si tu utilises le capteur, déclenche l'automatisation Denon sur le changement d'état de `binary_sensor.pc_allume`, et non sur le webhook.
