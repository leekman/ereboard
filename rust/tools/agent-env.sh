# À sourcer avant toute commande lourde d'un agent de portage :
#   source /Users/valentinestreguil/code/perso/ereboard-rust/rust/tools/agent-env.sh
# Node 22, tas node plafonné, un seul dossier target partagé, compilation limitée.
source ~/.nvm/nvm.sh >/dev/null && nvm use 22 >/dev/null
export NODE_OPTIONS="--max-old-space-size=4096"
export CARGO_TARGET_DIR="$HOME/.cache/ereboard-rust-target"
export CARGO_BUILD_JOBS=4
