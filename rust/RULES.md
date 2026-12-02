# Port rules

Behavior the port must keep exactly, learned from corrections. Every agent prompt rust-anything writes includes these rules. Edit them by hand, or add one with `rust-anything rules --add`.

- Avant toute commande lourde (cargo, node, rust-anything), sourcer rust/tools/agent-env.sh : tas node plafonné à 4 Go, target cargo partagé, 4 jobs. Ne jamais enregistrer de cas pour une fonction dont une boucle dépend d'un nombre d'entrée non borné sans --inputs réalistes.
- Toute valeur serde_json renvoyée par shared_core::port doit passer par crate::js_value::strip_undefined avant serde_json::from_value : le port représente undefined par {"$undefined": true}.
