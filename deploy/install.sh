#!/bin/sh
# Allod VPS installer (SPEC §2.3.5).
#
# Sets up the Allod Docker Compose stack from a release bundle and prints how to start
# it. It never starts the stack itself and never touches an existing .env.
#
# Runs as any user who can use Docker: as root it installs to /opt/allod, otherwise to
# ~/allod. sudo is only needed to install Docker when it is missing.
#
# Recommended: download, read, run:
#   curl -fsSLO https://allod.me/install.sh
#   less install.sh
#   sh install.sh
# Shortcut:
#   curl -fsSL https://allod.me/install.sh | sh
#
# Releases are published on Nostr, signed by the Allod release key below, and their
# files are stored on Blossom servers. This script does not read Nostr itself: once
# Docker is ready it runs `allod release fetch` from an Allod image pinned by digest.
# That finds the newest signed release on several relays, checks every event's
# signature against the release key, and downloads each file from whichever Blossom
# server has it, checking its sha256 against the signed release.
#
# Options:
#   --version VER       install release VER (e.g. 0.1.1) instead of the latest
#   --nightly           install the latest nightly build (untested; not for real funds)
#   --network NET       bitcoin (mainnet, the default), signet or testnet4; new installs only
#   --dir DIR           install directory (default /opt/allod as root, else ~/allod)
#   --name NAME         Docker Compose project name (default allod); a second stack on
#                       one host needs its own name, directory and ports
#   --bundle FILE       use a local allod-stack-<ver>.tar.gz instead of downloading;
#                       verified against SHA256SUMS next to it when present
#   --non-interactive   ask nothing; settings come from --env-file and defaults
#   --env-file FILE     KEY=VALUE settings applied over .env.example
#   -h, --help          show this help
set -eu

# Key that signs Allod releases (npub1md8jahxf2u9fh2mlufaa3kjhshn96wm8eqyck7y99fmyd76jwynq99sxe7).
RELEASE_PUBLISHER=db4f2edcc9570a9bab7fe27bd8da5785e65d3b67c8098b78852a7646fb527126
# Image that finds and downloads releases. scripts/render-bundle.sh pins it to the
# release's own allod image and fills in its tag; a copy of this file from a source
# checkout has no pin.
RELEASE_HELPER=${ALLOD_RELEASE_HELPER:-docker.io/allodme/allod@sha256:RELEASE_HELPER_DIGEST}
RELEASE_HELPER_TAG=
# Where Allod images are pulled from first. Every image is pinned by digest, so any
# registry that serves the same bytes will do, and Docker refuses anything else: the
# copies published on Nostr and Blossom, through ncontainer.io (space-separated registry
# prefixes), then the registry the release names.
MIRRORS=${ALLOD_IMAGE_MIRRORS-ncontainer.io/allod.me}
DIR=
NAME=
NETWORK_ARG=
VERSION=
BUNDLE=
INTERACTIVE=1
_yn='' _c='' # set by ask() through eval
ENV_IN=

say() { printf '%s\n' "$*" >&2; }
warn() { printf 'warning: %s\n' "$*" >&2; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

# The wordmark in Allod Geometric (the landing page's font), as a 90s demo-scene title:
# the logo, then teal letters with a dark teal drop shadow, copper bars in
# Allod's teal and orange, a starfield and greetz. Made by scripts/install-banner.py; the {X}
# tokens in the art are colour marks that sed swaps for escape codes (24-bit or 256 colours,
# ~ being ESC), or drops when NO_COLOR is set or stderr is not a terminal. Plain text without
# UTF-8.
banner() {
  case "${LC_ALL:-${LC_CTYPE:-${LANG:-}}}" in
    *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*) ;;
    *) printf '\n  allod - self-custodial Lightning on your own machine\n\n' >&2; return 0 ;;
  esac
  _sed='s/{[A-Za-z]}//g'
  if [ -t 2 ] && [ -z "${NO_COLOR:-}" ] && [ "${TERM:-dumb}" != dumb ]; then
    case "${COLORTERM:-}" in
      truecolor | 24bit) _sed='s/{Z}/~[0m/g;s/{A}/~[0;38;2;0;123;118m/g;s/{B}/~[0;38;2;247;246;240m/g;s/{C}/~[0;38;2;45;212;191m/g;s/{D}/~[0;38;2;45;212;191m/g;s/{E}/~[0;38;2;0;76;73;48;2;45;212;191m/g;s/{F}/~[0;38;2;153;246;228m/g;s/{G}/~[0;38;2;153;246;228;48;2;0;123;118m/g;s/{H}/~[0;38;2;0;123;118m/g;s/{I}/~[0;38;2;0;159;150m/g;s/{J}/~[0;38;2;204;251;241m/g;s/{K}/~[0;38;2;255;156;10m/g;s/{L}/~[0;38;2;0;92;88m/g;s/{M}/~[0;38;2;0;52;50m/g;s/{N}/~[0;38;2;0;159;150;48;2;0;123;118m/g;s/{O}/~[0;38;2;0;159;150;48;2;247;246;240m/g;s/{P}/~[0;38;2;94;234;212m/g;s/{Q}/~[0;38;2;247;246;240m/g;s/{R}/~[0;38;2;94;234;212;48;2;0;92;88m/g;s/{S}/~[0;38;2;0;92;88;48;2;94;234;212m/g;s/{T}/~[0;38;2;45;212;191m/g;s/{U}/~[0;38;2;0;123;118;48;2;247;246;240m/g;s/{V}/~[0;38;2;0;76;73m/g;s/{W}/~[0;38;2;0;123;118;48;2;0;76;73m/g;s/{X}/~[0;38;2;20;184;166m/g;s/{Y}/~[0;38;2;0;92;88;48;2;0;52;50m/g;s/{a}/~[0;38;2;20;184;166;48;2;0;52;50m/g;s/{b}/~[0;38;2;20;184;166;48;2;0;92;88m/g;s/{c}/~[0;38;2;255;156;10m/g;s/{d}/~[0;38;2;140;70;0;48;2;255;156;10m/g;s/{e}/~[0;38;2;255;214;140m/g;s/{f}/~[0;38;2;255;214;140;48;2;226;116;0m/g' ;;
      *) _sed='s/{Z}/~[0m/g;s/{A}/~[0;38;5;30m/g;s/{B}/~[0;38;5;255m/g;s/{C}/~[0;38;5;43m/g;s/{D}/~[0;38;5;43m/g;s/{E}/~[0;38;5;23;48;5;43m/g;s/{F}/~[0;38;5;122m/g;s/{G}/~[0;38;5;122;48;5;30m/g;s/{H}/~[0;38;5;30m/g;s/{I}/~[0;38;5;37m/g;s/{J}/~[0;38;5;158m/g;s/{K}/~[0;38;5;214m/g;s/{L}/~[0;38;5;23m/g;s/{M}/~[0;38;5;23m/g;s/{N}/~[0;38;5;37;48;5;30m/g;s/{O}/~[0;38;5;37;48;5;255m/g;s/{P}/~[0;38;5;86m/g;s/{Q}/~[0;38;5;255m/g;s/{R}/~[0;38;5;86;48;5;23m/g;s/{S}/~[0;38;5;23;48;5;86m/g;s/{T}/~[0;38;5;43m/g;s/{U}/~[0;38;5;30;48;5;255m/g;s/{V}/~[0;38;5;23m/g;s/{W}/~[0;38;5;30;48;5;23m/g;s/{X}/~[0;38;5;37m/g;s/{Y}/~[0;38;5;23;48;5;23m/g;s/{a}/~[0;38;5;37;48;5;23m/g;s/{b}/~[0;38;5;37;48;5;23m/g;s/{c}/~[0;38;5;214m/g;s/{d}/~[0;38;5;94;48;5;214m/g;s/{e}/~[0;38;5;223m/g;s/{f}/~[0;38;5;223;48;5;166m/g' ;;
    esac
    _sed=$(printf '%s' "$_sed" | tr '~' '\033')
  fi
  printf '\n' >&2
  sed -e "$_sed" -e 's/^/  /' >&2 <<'ART'
                {A}·{Z}    {B}·{Z}       {C}.{A}·{Z}          {A}·{Z}       {A}.{Z} {A}.{Z}    {A}·{Z}                  {A}·{Z}
{D}▄{E}▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀{D}▄{Z}
{F}▀{G}▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀{F}▀{Z}
       {C}+{Z}                {B}·{Z} {A}+{Z} {A}·{Z} {C}·{Z}         {B}·{Z}
   {H}▄██{I}████████████▄{Z}                  {J}▄▄▄{Z}  {J}▄▄▄{Z}                       {J}▄▄▄{Z}
   {H}███{I}████{K}██{I}███████{Z}                  {J}███{L}█{M}▄{J}███{L}█{M}▄{Z}                     {J}███{L}█{M}▄{Z}
   {H}███{N}▀{I}███{O}▀▀{I}███████{Z}      {P}▄▄█████▄▄{Z}   {P}███{L}█{M}█{P}███{L}█{M}█{Z} {P}▄▄█████▄▄{Z}    {P}▄▄████████{L}█{M}█{Z}
   {H}████{N}▀{I}█{Q}████{I}██████{Z}     {P}▄██{R}▀▀▀▀▀{P}██{S}▀{M}▄{Z} {P}███{L}█{M}█{P}███{L}█{M}█{P}▄██{R}▀▀▀▀▀{P}██{S}▀{M}▄{Z} {P}▄██{R}▀▀▀▀▀{P}███{L}█{M}█{Z}
   {H}█████{Q}██{N}▀▀{Q}██{N}▀▀▀{H}██{Z}     {T}███{L}█{M}█▀▀▀{T}███{L}█{M}▄{T}███{L}█{M}█{T}███{L}█{M}█{T}███{L}█{M}█▀▀▀{T}███{L}█{M}▄{T}███{L}█{M}█▀▀▀{T}███{L}█{M}█{Z}
   {H}███{U}▀{Q}██{H}█{Q}██{H}█{Q}██{U}▀{H}███{Z}     {T}███{L}█{M}█{Z}   {T}███{L}█{M}█{T}███{L}█{M}█{T}███{L}█{M}█{T}███{L}█{M}█{Z}   {T}███{L}█{M}█{T}███{L}█{M}█{Z}   {T}███{L}█{M}█{Z}
   {V}█{W}▀{H}██████████████{Z}      {X}██████████{L}█{M}█{X}███{L}█{M}█{X}███{L}█{M}█{Z} {X}█████████{L}█{Y}▀{M}█{Z} {X}█████████{L}█{Y}▀{M}█{Z}
   {V}▀███{W}▀▀{H}█████████▀{Z}       {L}▀{a}▀{b}▀▀▀▀▀▀▀{L}█{M}█{X}▀{b}▀▀{L}█{M}█{X}▀{b}▀▀{L}█{M}█{Z}  {L}▀{a}▀{b}▀▀▀▀{L}█{Y}▀▀{M}█{Z}   {L}▀{a}▀{b}▀▀▀▀{L}█{Y}▀▀{M}█{Z}
                             {M}▀▀▀▀▀▀▀▀{Z}  {M}▀▀▀{Z}  {M}▀▀▀{Z}     {M}▀▀▀▀▀{Z}        {M}▀▀▀▀▀{Z}
{C}*{Z}                        {C}.{Z}       {B}·{Z}             {A}·{Z}      {A}*{Z}                 {C}*{Z}
{c}▄{d}▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀{c}▄{Z}
{e}▀{f}▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀{e}▀{Z}
              {A}*{Z}   {A}+·{Z}  {A}.{Z}           {C}*{Z}         {C}+·{Z}   {B}·{Z}  {C}·{Z}
                      {A}-=[ {B}self-custodial lightning{A} ]=-{Z}
            {C}nostr wallet connect{A} · {C}bolt12{A} · {C}your node, your keys{Z}
{Z}
             {c}greetz: {A}ldk · nostr · bitcoin core · all the plebs{Z}
ART
  printf '\n' >&2
}

usage() {
  cat <<'EOF2'
Usage: install.sh [options]
  --version VER       install release VER (e.g. 0.1.1) instead of the latest
  --nightly           install the latest nightly build (untested; not for real funds)
  --network NET       bitcoin (mainnet, the default), signet or testnet4; new installs only
  --dir DIR           install directory (default /opt/allod as root, else ~/allod)
  --name NAME         Docker Compose project name (default allod); a second stack on
                      one host needs its own name (e.g. allod2), --dir and ports
  --bundle FILE       use a local allod-stack-<ver>.tar.gz instead of downloading
  --non-interactive   ask nothing; settings come from --env-file and defaults
  --env-file FILE     KEY=VALUE settings applied over .env.example
EOF2
}

while [ $# -gt 0 ]; do
  case $1 in
    --version) VERSION=${2:?--version needs a value}; VERSION=${VERSION#v}; shift 2 ;;
    --nightly) VERSION=nightly; shift ;;
    --network) NETWORK_ARG=${2:?--network needs a value}; shift 2 ;;
    --dir) DIR=${2:?--dir needs a value}; shift 2 ;;
    --name) NAME=${2:?--name needs a value}; shift 2 ;;
    --bundle) BUNDLE=${2:?--bundle needs a file}; shift 2 ;;
    --non-interactive) INTERACTIVE=0; shift ;;
    --env-file) ENV_IN=${2:?--env-file needs a file}; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown option $1 (see --help)" ;;
  esac
done
banner
case $NAME in
  ''|[a-z0-9]|[a-z0-9]*[a-z0-9_-]) ;;
  *) die "--name: use lowercase letters, digits, - and _ (starting with a letter or digit)" ;;
esac
case $NAME in *[!a-z0-9_-]*) die "--name: use lowercase letters, digits, - and _" ;; esac
case $NETWORK_ARG in
  ''|bitcoin|signet|testnet4) ;;
  mainnet) NETWORK_ARG=bitcoin ;;
  *) die "--network: use bitcoin (mainnet), signet or testnet4" ;;
esac

# --- prompts (read from the terminal, so `curl | sh` works) ---------------------------

if [ "$INTERACTIVE" = 1 ]; then
  { : </dev/tty; } 2>/dev/null || die "no terminal to ask questions on; use --non-interactive --env-file FILE"
fi

# ask VAR "question" [default]
ask() {
  _def=${3:-}
  if [ "$INTERACTIVE" = 0 ]; then eval "$1=\$_def"; return; fi
  if [ -n "$_def" ]; then printf '%s [%s]: ' "$2" "$_def" >/dev/tty; else printf '%s: ' "$2" >/dev/tty; fi
  IFS= read -r _ans </dev/tty || _ans=
  [ -n "$_ans" ] || _ans=$_def
  eval "$1=\$_ans"
}

# ask_secret VAR "question" (no echo)
ask_secret() {
  if [ "$INTERACTIVE" = 0 ]; then eval "$1="; return; fi
  printf '%s: ' "$2" >/dev/tty
  stty -echo </dev/tty 2>/dev/null || true
  IFS= read -r _ans </dev/tty || _ans=
  stty echo </dev/tty 2>/dev/null || true
  printf '\n' >/dev/tty
  eval "$1=\$_ans"
}

# confirm "question" y|n -> exit status
confirm() {
  if [ "$INTERACTIVE" = 0 ]; then [ "$2" = y ]; return; fi
  while :; do
    if [ "$2" = y ]; then ask _yn "$1 (Y/n)" y; else ask _yn "$1 (y/N)" n; fi
    case $_yn in [Yy]|[Yy][Ee][Ss]) return 0 ;; [Nn]|[Nn][Oo]) return 1 ;; esac
  done
}

# choose VAR "question" default opt1 "desc1" opt2 "desc2" ...
choose() {
  _var=$1 _q=$2 _def=$3; shift 3
  if [ "$INTERACTIVE" = 0 ]; then eval "$_var=\$_def"; return; fi
  printf '%s\n' "$_q" >/dev/tty
  _i=0 _opts=
  while [ $# -gt 0 ]; do
    _i=$((_i + 1)); _opts="$_opts $1"
    if [ "$1" = "$_def" ]; then _mark='*'; else _mark=' '; fi
    printf ' %s %d) %-18s %s\n' "$_mark" "$_i" "$1" "$2" >/dev/tty
    shift 2
  done
  while :; do
    ask _c "Choice (number or name)" "$_def"
    _i=0
    for _o in $_opts; do
      _i=$((_i + 1))
      if [ "$_c" = "$_i" ] || [ "$_c" = "$_o" ]; then eval "$_var=\$_o"; return; fi
    done
    say "Pick one of:$_opts"
  done
}

# --- .env editing ------------------------------------------------------------------------

# set_env FILE KEY VALUE: replaces "KEY=..." or a commented "#KEY=..." / "# KEY=..." line,
# else appends. Values with characters .env would misread are single-quoted.
set_env() {
  case $3 in
    *"'"*) die "$2: values cannot contain a single quote" ;;
    *[!A-Za-z0-9_./:@,+=-]*) _v="'$3'" ;;
    *) _v=$3 ;;
  esac
  K=$2 V=$_v awk '
    BEGIN { k = ENVIRON["K"]; v = ENVIRON["V"]; done = 0 }
    !done && ($0 ~ "^" k "=" || $0 ~ "^# ?" k "=") { print k "=" v; done = 1; next }
    { print }
    END { if (!done) print k "=" v }
  ' "$1" >"$1.tmp"
  cat "$1.tmp" >"$1" && rm -f "$1.tmp"
}

# get_env FILE KEY: value of an uncommented KEY line, quotes stripped
get_env() {
  sed -n "s/^$2=//p" "$1" | tail -n 1 | sed -e "s/^'\(.*\)'\$/\1/" -e 's/^"\(.*\)"$/\1/'
}

# offer_updates FILE: asks for the update button in the web UI, unless it is on already.
offer_updates() {
  _p=$(get_env "$1" COMPOSE_PROFILES)
  case ",$_p," in
    *,updates,*) ;;
    *)
      [ "$INTERACTIVE" = 1 ] || return 0
      say ""
      say "Updates from the web UI: a button there installs new Allod releases, after you sign"
      say "with your Nostr signer. It adds a small service that can use Docker, which amounts to"
      say "root on this host. The service installs only newer releases signed by the Allod release"
      say "key, and Allod itself gets no access to Docker. Without it, run this installer to update."
      confirm "Allow updates from the web UI?" y || return 0
      set_env "$1" COMPOSE_PROFILES "${_p:+$_p,}updates" ;;
  esac
  if [ "$ROOTLESS" = 1 ] && [ -z "$(get_env "$1" ALLOD_DOCKER_SOCK)" ]; then
    _s=${DOCKER_HOST:-$(docker context inspect -f '{{.Endpoints.docker.Host}}' 2>/dev/null || true)}
    case $_s in unix://*) set_env "$1" ALLOD_DOCKER_SOCK "${_s#unix://}" ;; esac
  fi
}

secret() { od -An -tx1 -N24 /dev/urandom | tr -d ' \n'; }

# --- host checks -----------------------------------------------------------------------

ME=${USER:-}; [ -n "$ME" ] || ME=$(id -un 2>/dev/null | head -n 1); [ -n "$ME" ] || ME=$(id -u)
# project_dir NAME: directory of the Compose project NAME on this host (running or
# stopped), empty if there is none.
project_dir() {
  have docker || return 0
  _f=$(docker compose ls --all --filter "name=$1" --format json 2>/dev/null |
    tr '{' '\n' | grep "\"Name\":\"$1\"" | sed -n 's/.*"ConfigFiles":"\([^",]*\).*/\1/p' | head -n 1)
  [ -n "$_f" ] && [ -f "$_f" ] && dirname "$_f"
  return 0
}
# abs DIR: physical path of an existing directory, empty otherwise.
abs() { (cd "$1" 2>/dev/null && pwd -P) || true; }

# Without --dir, an update goes where the running stack of this name (default "allod")
# lives, not to the default directory next to it. Asked first: it may be a stack the
# owner did not mean to touch (a second install wants --dir and --name instead).
if [ -z "$DIR" ]; then
  running=$(project_dir "${NAME:-allod}")
  if [ -n "$running" ]; then
    say "Found the Allod stack \"${NAME:-allod}\" in $running."
    if ! confirm "Update it?" y; then
      say "To install a separate copy next to it, give it its own directory, name and ports:"
      say "  install.sh --dir ~/allod2 --name allod2 --env-file ports.env"
      say "  (ports.env: ALLOD_HTTP_BIND=127.0.0.1:8030 and ALLOD_LIGHTNING_PORT=9736)"
      exit 1
    fi
    DIR=$running
    say "Updating the existing Allod stack in $DIR (use --dir to choose another directory)."
  fi
fi
if [ "$(id -u)" = 0 ]; then
  SUDO=
  [ -n "$DIR" ] || DIR=/opt/allod
else
  SUDO=sudo
  [ -n "$DIR" ] || DIR=${HOME:?HOME is not set}/allod
fi

OS_ID='' OS_VER='' OS_CODENAME=''
if [ -r /etc/os-release ]; then
  # In a subshell: os-release sets VERSION, NAME, ID..., which would clobber ours.
  # shellcheck disable=SC1091
  os_field() { (. /etc/os-release; eval "printf '%s' \"\${$1:-}\""); }
  OS_ID=$(os_field ID) OS_VER=$(os_field VERSION_ID)
  OS_CODENAME=$(os_field UBUNTU_CODENAME)
  [ -n "$OS_CODENAME" ] || OS_CODENAME=$(os_field VERSION_CODENAME)
fi
os_ok=0
case $OS_ID in
  debian) [ "${OS_VER%%.*}" -ge 12 ] 2>/dev/null && os_ok=1 ;;
  ubuntu) [ "${OS_VER%%.*}" -ge 22 ] 2>/dev/null && os_ok=1 ;;
esac
[ "$os_ok" = 1 ] || warn "supported hosts are Debian 12+ and Ubuntu 22.04+ (found ${OS_ID:-unknown} ${OS_VER}); continuing"

case $(uname -m) in
  x86_64|amd64) ARCH=amd64 ;;
  aarch64|arm64) ARCH=arm64 ;;
  *) die "unsupported CPU architecture $(uname -m) (amd64 or arm64 only)" ;;
esac

for t in tar sha256sum awk sed od; do have "$t" || die "missing $t"; done

# The Compose project name keeps stacks apart: containers, network and volumes
# (<name>_ldk-data, ...) all carry it. An installed stack keeps the name in its .env;
# a new one takes --name, else COMPOSE_PROJECT_NAME from --env-file, else "allod".
if [ -f "$DIR/.env" ]; then
  PROJECT=$(get_env "$DIR/.env" COMPOSE_PROJECT_NAME); PROJECT=${PROJECT:-allod}
  [ -z "$NAME" ] || [ "$NAME" = "$PROJECT" ] \
    || die "$DIR is the stack \"$PROJECT\"; renaming it would leave its data behind in ${PROJECT}_* volumes"
  installed=$(get_env "$DIR/.env" ALLOD_NETWORK); installed=${installed:-bitcoin}
  [ -z "$NETWORK_ARG" ] || [ "$NETWORK_ARG" = "$installed" ] \
    || die "$DIR runs on $installed; a node cannot change its network. Install a separate stack (--dir, --name) for $NETWORK_ARG"
else
  PROJECT=$NAME
  [ -n "$PROJECT" ] || [ -z "$ENV_IN" ] || PROJECT=$(get_env "$ENV_IN" COMPOSE_PROJECT_NAME)
  PROJECT=${PROJECT:-allod}
fi
# Same name from another directory: `docker compose up` would recreate that stack's
# containers from this configuration, on its volumes (wallet included).
other=$(project_dir "$PROJECT")
if [ -n "$other" ] && [ "$(abs "$other")" != "$(abs "$DIR")" ]; then
  die "the Allod stack \"$PROJECT\" already lives in $other. Update it with --dir $other, or install a separate copy with its own --name (e.g. --name allod2) and ports"
fi

MEM_MB=$(awk '/^MemTotal:/ { print int($2 / 1024) }' /proc/meminfo 2>/dev/null || echo 0)
mkdir -p "$DIR"
DISK_GB=$(df -Pk "$DIR" | awk 'NR == 2 { print int($4 / 1048576) }')
say "Host: ${OS_ID:-unknown} ${OS_VER}, $(uname -m), ${MEM_MB} MiB RAM, ${DISK_GB} GiB free in $DIR"

port_busy() {
  have ss || return 1
  [ -n "$(ss -Hltn "sport = :$1" 2>/dev/null)" ]
}

# --- Docker ------------------------------------------------------------------------------

install_docker() {
  case $OS_ID in debian|ubuntu) ;; *) die "install Docker Engine and the compose plugin yourself: https://docs.docker.com/engine/install/" ;; esac
  [ -n "$OS_CODENAME" ] || die "cannot tell the $OS_ID release codename; install Docker yourself"
  if [ -n "$SUDO" ]; then
    have sudo || die "installing Docker needs root: run this as root, or install sudo"
    say "Installing Docker needs root; sudo may ask for your password."
  fi
  say "Installing Docker Engine from download.docker.com..."
  $SUDO env DEBIAN_FRONTEND=noninteractive apt-get update -q
  $SUDO env DEBIAN_FRONTEND=noninteractive apt-get install -y -q ca-certificates curl
  $SUDO install -m 0755 -d /etc/apt/keyrings
  curl -fsSL "https://download.docker.com/linux/$OS_ID/gpg" | $SUDO tee /etc/apt/keyrings/docker.asc >/dev/null
  $SUDO chmod a+r /etc/apt/keyrings/docker.asc
  echo "deb [arch=$(dpkg --print-architecture) signed-by=/etc/apt/keyrings/docker.asc] https://download.docker.com/linux/$OS_ID $OS_CODENAME stable" \
    | $SUDO tee /etc/apt/sources.list.d/docker.list >/dev/null
  $SUDO env DEBIAN_FRONTEND=noninteractive apt-get update -q
  $SUDO env DEBIAN_FRONTEND=noninteractive apt-get install -y -q docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
  $SUDO systemctl enable --now docker
  if [ -n "$SUDO" ]; then
    $SUDO usermod -aG docker "$ME"
    say ""
    say "Docker is installed and $ME was added to the docker group."
    say "Log out and back in (or run: newgrp docker), then run install.sh again."
    exit 0
  fi
}

if ! have docker || ! docker compose version >/dev/null 2>&1; then
  say "Docker Engine with the compose plugin is not installed."
  if confirm "Install it from Docker's apt repository now?" y; then install_docker
  else die "Allod needs Docker Engine and the compose plugin"; fi
fi
if ! docker_err=$(docker info 2>&1 >/dev/null); then
  case $docker_err in
    *"permission denied"*)
      die "$ME cannot use Docker. Either add $ME to the docker group (sudo usermod -aG docker $ME, then log in again; members of that group are effectively root on this host), set up rootless Docker (https://docs.docker.com/engine/security/rootless/), or run this as root" ;;
    *) die "cannot reach the Docker daemon: $docker_err" ;;
  esac
fi
ROOTLESS=0
case $(docker info -f '{{range .SecurityOptions}}{{.}} {{end}}' 2>/dev/null) in *rootless*) ROOTLESS=1 ;; esac

# --- release bundle ----------------------------------------------------------------------

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

if [ -n "$BUNDLE" ]; then
  [ -f "$BUNDLE" ] || die "no such file $BUNDLE"
  sums="$(dirname "$BUNDLE")/SHA256SUMS"
  name=$(basename "$BUNDLE")
  if [ -f "$sums" ] && grep -q " \*\{0,1\}$name\$" "$sums"; then
    (cd "$(dirname "$BUNDLE")" && grep " \*\{0,1\}$name\$" SHA256SUMS | sha256sum -c -) >&2 || die "checksum mismatch for $BUNDLE"
  else
    warn "no SHA256SUMS entry next to $BUNDLE; not verified"
  fi
  cp "$BUNDLE" "$WORK/$name"
else
  case $RELEASE_HELPER in
    *RELEASE_HELPER_DIGEST*)
      die "this install.sh comes from a source checkout and pins no release image. Use the released one (curl -fsSL https://allod.me/install.sh), --bundle with a local bundle, or set ALLOD_RELEASE_HELPER to an allod image" ;;
  esac
  case $VERSION in
    '') set -- --channel main ;;
    nightly) set -- --channel nightly ;;
    *) set -- --channel main --version "$VERSION" ;;
  esac
  # The files must belong to the installing user: the same uid inside the container,
  # or container root, which is this user under rootless Docker.
  uid="$(id -u):$(id -g)"; [ "$ROOTLESS" = 1 ] && uid=0:0
  mkdir "$WORK/dl"
  # The helper image itself comes through the mirrors first, by the same digest.
  helper=$RELEASE_HELPER
  case $RELEASE_HELPER in
    *@sha256:*)
      hdigest=${RELEASE_HELPER#*@}
      for reg in $MIRRORS; do
        # ncontainer.io answers a digest only after the image was asked for by tag.
        [ -z "$RELEASE_HELPER_TAG" ] || docker manifest inspect "$reg/allod:$RELEASE_HELPER_TAG" >/dev/null 2>&1 || true
        if docker pull -q "$reg/allod@$hdigest" >/dev/null 2>&1; then
          helper="$reg/allod@$hdigest"
          break
        fi
      done ;;
  esac
  say "Looking up the ${VERSION:-latest} release on Nostr (signed by npub1md8jahx...) with ${helper%@*}..."
  docker run --rm --pull missing --user "$uid" -v "$WORK/dl:/out" "$helper" \
    release fetch --publisher "$RELEASE_PUBLISHER" --out /out \
    --file 'allod-stack-*' --file SHA256SUMS "$@" >"$WORK/version" \
    || die "cannot get the release (relays or Blossom servers unreachable?). Try again, or use --bundle"
  name=$(awk '{ sub(/^\*/, "", $2) } $2 ~ /^allod-stack-.*\.tar\.gz$/ { print $2; exit }' "$WORK/dl/SHA256SUMS")
  { [ -n "$name" ] && [ -f "$WORK/dl/$name" ]; } || die "the release has no allod-stack bundle"
  (cd "$WORK/dl" && grep " \*\{0,1\}$name\$" SHA256SUMS | sha256sum -c -) >&2 || die "checksum mismatch for $name"
  mv "$WORK/dl/$name" "$WORK/$name"
fi
VERSION=${name#allod-stack-}; VERSION=${VERSION%.tar.gz}
case $VERSION in nightly-*) warn "$VERSION is a nightly build: untested, for test networks, not for real funds" ;; esac
tar -C "$WORK" -xzf "$WORK/$name"
SRC="$WORK/allod-stack-$VERSION"
{ [ -f "$SRC/compose.yaml" ] && [ -f "$SRC/.env.example" ]; } || die "$name is not an Allod stack bundle"

# Where the Allod images come from: $MIRRORS first, then the registry the release names.
# Nightly builds started by hand can be amd64 only: check the pinned images have this
# host's architecture before writing anything.
awk '$1 == "image:" && $2 ~ /@sha256:/ { print $2 }' "$SRC/compose.yaml" | sort -u >"$WORK/refs"
: >"$WORK/moved"
# A registry that never answers must not stall the install (a mirror's first lookup of a
# tag can take a while: ncontainer.io resolves it on Nostr).
inspect() {
  if have timeout; then timeout 90 docker manifest inspect "$1"; else docker manifest inspect "$1"; fi
}
n_refs=$(wc -l <"$WORK/refs" | tr -d ' ')
say "Checking the $n_refs images of $VERSION on the registries (${MIRRORS:+$MIRRORS first, }this can take a minute)..."
i=0
while IFS= read -r ref; do
  repo=${ref%@*} digest=${ref#*@}
  image=${repo##*/} home=${repo%/*}
  i=$((i + 1))
  printf '  [%s/%s] %s ' "$i" "$n_refs" "$image" >&2
  # Only Allod's own images are mirrored; others (caddy, postgres...) stay where they are.
  case $image in allod|allod-*) tries="$MIRRORS $home" ;; *) tries=$home ;; esac
  manifest='' found=''
  for reg in $tries; do
    if manifest=$(inspect "$reg/$image@$digest" 2>/dev/null); then
      found="$reg/$image@$digest"
      break
    fi
    # ncontainer.io answers a digest only after the image was asked for by tag (it
    # learns digests from the tag map); the release version is the image tag.
    [ "$reg" != "$home" ] || continue
    inspect "$reg/$image:$VERSION" >/dev/null 2>&1 || continue
    if manifest=$(inspect "$reg/$image@$digest" 2>/dev/null); then
      found="$reg/$image@$digest"
      break
    fi
  done
  if [ -z "$found" ]; then
    say "(no answer)"
    warn "no registry answers for $image@$digest (tried: $tries); not checking its architectures"
    continue
  fi
  say "ok (${found%/*@*})"
  [ "$found" = "$ref" ] || printf '%s %s\n' "$ref" "$found" >>"$WORK/moved"
  case $manifest in *'"manifests"'*) ;; *) continue ;; esac
  if ! printf '%s' "$manifest" | grep -q "\"architecture\": *\"$ARCH\""; then
    die "$VERSION has no linux/$ARCH image for $repo (an amd64-only build). Use a release, or a nightly built for $ARCH."
  fi
done <"$WORK/refs"
# Same digests, other registry: only the part before @sha256 changes.
while read -r from to; do
  sed -i "s#image: $from\$#image: $to#" "$SRC/compose.yaml"
done <"$WORK/moved"
if [ -s "$WORK/moved" ]; then
  say "Images: $(awk '{ n = $2; sub(/\/[^\/]*@.*/, "", n); print n }' "$WORK/moved" | sort -u | tr '\n' ' ')(same digests as the release)"
fi

# An image that did not change keeps its reference, whichever registry answered this time:
# Compose restarts a service when the reference changes, even to the same digest.
if [ -f "$DIR/compose.yaml" ]; then
  awk '$1 == "image:" && $2 ~ /@sha256:/ { print $2 }' "$DIR/compose.yaml" | sort -u >"$WORK/installed"
  while IFS= read -r old; do
    sed -i "s#image: [^ ]*/${old##*/}\$#image: $old#" "$SRC/compose.yaml"
  done <"$WORK/installed"
fi

# --- install files -----------------------------------------------------------------------

ENV="$DIR/.env"
EXISTING=0
[ -f "$ENV" ] && EXISTING=1

for f in compose.yaml Caddyfile litestream.yml updater.sh .env.example; do
  [ -f "$SRC/$f" ] || continue
  if [ -f "$DIR/$f" ] && ! cmp -s "$SRC/$f" "$DIR/$f"; then cp -p "$DIR/$f" "$DIR/$f.bak"; fi
  # In place (same inode): a running container that bind-mounts the file (Caddy's
  # Caddyfile) sees the new content; replacing the file would leave it the old one.
  if [ -f "$DIR/$f" ]; then cat "$SRC/$f" >"$DIR/$f"; else install -m 0644 "$SRC/$f" "$DIR/$f"; fi
  chmod 0644 "$DIR/$f"
done

if [ "$EXISTING" = 1 ]; then
  # Never regenerate an existing configuration: it holds the stack's settings and
  # passwords. Only move it to the new release's images.
  set_env "$ENV" ALLOD_VERSION "$VERSION"
  # The image registry moved with the repository. Release bundles pin absolute image
  # references, but keep the setting pointing at the new registry for bundles that still
  # use ${ALLOD_REGISTRY}. A registry the owner chose is left alone.
  case $(get_env "$ENV" ALLOD_REGISTRY) in
    ''|ghcr.io/frnandu|ghcr.io/allod-me|ghcr.io/allodme|docker.io/fmar) set_env "$ENV" ALLOD_REGISTRY docker.io/allodme ;;
  esac
  if [ -n "$(get_env "$ENV" LITESTREAM_REPLICA_URL)" ]; then
    case $(get_env "$ENV" LITESTREAM_REPLICA_URL) in
      s3://*) ;;
      *) die "existing backup target cannot provide atomic cross-host fencing; migrate it to s3:// before upgrading" ;;
    esac
    [ -n "$(get_env "$ENV" ALLOD_INSTANCE_ID)" ] \
      || set_env "$ENV" ALLOD_INSTANCE_ID "$(secret)"
  fi
  offer_updates "$ENV"
  chmod 0600 "$ENV"
  say ""
  say "Existing installation in $DIR: kept your .env, updated the stack files to $VERSION."
  if [ "$(get_env "$ENV" ALLOD_CHAIN)" = electrum ]; then
    say ""
    warn "the Lightning node no longer supports Electrum servers: it moves to the same provider's"
    warn "Esplora server, else LDK_ESPLORA_URL. Choose another in Allod (Settings > Bitcoin) if it waits."
  fi
  say "Edit $ENV by hand to change settings (compare with $DIR/.env.example)."
else
  umask 077
  cp "$SRC/.env.example" "$ENV.new"
  chmod 0600 "$ENV.new"

  if [ -n "$ENV_IN" ]; then
    [ -f "$ENV_IN" ] || die "no such file $ENV_IN"
    while IFS= read -r line || [ -n "$line" ]; do
      case $line in ''|'#'*) continue ;; *=*) ;; *) continue ;; esac
      k=${line%%=*} v=${line#*=}
      v=$(printf '%s' "$v" | sed -e "s/^'\(.*\)'\$/\1/" -e 's/^"\(.*\)"$/\1/')
      set_env "$ENV.new" "$k" "$v"
    done <"$ENV_IN"
  fi

  # Defaults below come from the env file (if any), else from .env.example.
  cur() { get_env "$ENV.new" "$1"; }

  # Mainnet unless --network (or ALLOD_NETWORK in --env-file) says otherwise: not asked,
  # so a test network is always a deliberate choice.
  [ -z "$NETWORK_ARG" ] || set_env "$ENV.new" ALLOD_NETWORK "$NETWORK_ARG"
  NETWORK=$(cur ALLOD_NETWORK); NETWORK=${NETWORK:-bitcoin}
  case $NETWORK in
    bitcoin|signet|testnet4) ;;
    *) die "ALLOD_NETWORK=$NETWORK: use bitcoin, signet or testnet4" ;;
  esac
  set_env "$ENV.new" ALLOD_NETWORK "$NETWORK"
  # .env.example's LSPS2 LSP is a mainnet node: a test network starts without one, unless
  # the env file named its own.
  if [ "$NETWORK" != bitcoin ] && [ "$(cur LDK_LSPS2_LSP)" = "$(get_env "$SRC/.env.example" LDK_LSPS2_LSP)" ]; then
    set_env "$ENV.new" LDK_LSPS2_LSP ""
  fi

  if [ "$INTERACTIVE" = 1 ]; then
    say ""
    say "== Allod $VERSION setup =="
    case $NETWORK in
      bitcoin) say "Bitcoin network: mainnet (real funds). For a test network, run again with --network signet or --network testnet4." ;;
      *) say "Bitcoin network: $NETWORK (test network, coins have no value)." ;;
    esac
    say "Press Enter to keep the default shown in brackets."
    say ""

    choose CHAIN "Chain source:" "$(cur ALLOD_CHAIN)" \
      bundled "own pruned Bitcoin Core in this stack: 2 vCPU, 4 GB RAM, 50 GB SSD; sync takes hours to days" \
      external-bitcoind "a Bitcoin Core node you already run (RPC access)" \
      esplora "public or own Esplora server: 1 GB RAM, 20 GB; less private"
    set_env "$ENV.new" ALLOD_CHAIN "$CHAIN"

    case $CHAIN in
      bundled)
        if confirm "Keep the full blockchain (unpruned, about 800 GB disk)?" n; then
          set_env "$ENV.new" BITCOIN_PRUNE 0
        fi ;;
      external-bitcoind)
        say "Docker containers cannot reach the host's 127.0.0.1; use an address they can reach."
        ask v "Bitcoin Core RPC address (host:port)" "$(cur BITCOIND_RPC_ADDRESS | sed 's/^bitcoind:.*//')"
        [ -n "$v" ] || die "an RPC address is required"
        set_env "$ENV.new" BITCOIND_RPC_ADDRESS "$v"
        ask v "RPC user" "$(cur BITCOIND_RPC_USER)"
        set_env "$ENV.new" BITCOIND_RPC_USER "$v"
        ask_secret v "RPC password"
        [ -n "$v" ] || die "an RPC password is required"
        set_env "$ENV.new" BITCOIND_RPC_PASS "$v"
        say "Allod also reads sync progress over RPC (getblockchaininfo, getnetworkinfo, estimatesmartfee)."
        if confirm "Use a separate read-only RPC user for that?" n; then
          ask v "Read-only RPC user" "allod-ro"
          set_env "$ENV.new" BITCOIND_RO_RPC_USER "$v"
          ask_secret v "Read-only RPC password"
          set_env "$ENV.new" BITCOIND_RO_RPC_PASS "$v"
        else
          set_env "$ENV.new" BITCOIND_RO_RPC_USER "$(cur BITCOIND_RPC_USER)"
          set_env "$ENV.new" BITCOIND_RO_RPC_PASS "$(cur BITCOIND_RPC_PASS)"
        fi ;;
      esplora)
        case $NETWORK in
          bitcoin) d=https://electrs.getalbypro.com ;;
          signet) d=https://mempool.space/signet/api ;;
          testnet4) d=https://mempool.space/testnet4/api ;;
        esac
        ask v "Esplora server URL" "$d"
        [ -n "$v" ] || die "an Esplora URL is required"
        set_env "$ENV.new" LDK_ESPLORA_URL "$v" ;;
    esac

    say ""
    say "Announcing a public address lets other nodes find and connect to yours (needed"
    say "to receive channels from peers). Leave empty for a private node."
    ask v "Public address to announce (e.g. 203.0.113.7:9735, empty for none)" ""
    set_env "$ENV.new" ALLOD_ANNOUNCE_ADDRESSES "$v"
    if [ -n "$v" ] && [ -z "$(cur ALLOD_ALIAS)" ]; then
      say "Public channels also need a node alias: set ALLOD_ALIAS in $ENV before opening one."
    fi

    say ""
    say "HTTPS: with a domain pointing at this server, Caddy serves the web UI with a"
    say "Let's Encrypt certificate. Without one, the UI is reachable only over an SSH tunnel"
    say "or Tor, never as plain HTTP on the public IP."
    ask DOMAIN "Domain (empty for none)" "$(cur ALLOD_DOMAIN)"
    PROFILES=
    case $CHAIN in bundled) PROFILES=bundled ;; esac
    if [ -n "$DOMAIN" ]; then
      ask EMAIL "Email for Let's Encrypt" "$(cur ACME_EMAIL)"
      set_env "$ENV.new" ALLOD_DOMAIN "$DOMAIN"
      set_env "$ENV.new" ACME_EMAIL "$EMAIL"
      set_env "$ENV.new" ALLOD_PUBLIC_URL "https://$DOMAIN"
      PROFILES="$PROFILES,https"
      if have getent && ! getent hosts "$DOMAIN" >/dev/null 2>&1; then
        warn "$DOMAIN does not resolve yet; point its DNS A/AAAA record at this server before starting"
      fi
    else
      say ""
      say "Lightning addresses: without a domain, Settings > Public name can still give"
      say "each account a BIP-353 address on twelve.cash (free) or clank.money (paid)."
    fi

    say ""
    if confirm "Publish the web UI and Lightning port as Tor onion services?" "$([ -n "$DOMAIN" ] && echo n || echo y)"; then
      PROFILES="$PROFILES,tor"
    fi

    say ""
    say "Backups: Litestream continuously copies channel state and the Allod database"
    say "to S3-compatible storage. The same replica provides cross-host fencing."
    if confirm "Configure a backup target now?" y; then
      ask v "Replica URL (s3://bucket/path)" "$(cur LITESTREAM_REPLICA_URL)"
      if [ -n "$v" ]; then
        case $v in s3://*) ;; *) die "managed channel backups require an s3:// replica for cross-host fencing" ;; esac
        set_env "$ENV.new" LITESTREAM_REPLICA_URL "$v"
        ask k "S3 access key id" "$(cur LITESTREAM_ACCESS_KEY_ID)"
        set_env "$ENV.new" LITESTREAM_ACCESS_KEY_ID "$k"
        ask_secret k "S3 secret access key"
        set_env "$ENV.new" LITESTREAM_SECRET_ACCESS_KEY "$k"
        instance_id=$(cur ALLOD_INSTANCE_ID)
        [ -n "$instance_id" ] || instance_id=$(secret)
        set_env "$ENV.new" ALLOD_INSTANCE_ID "$instance_id"
        PROFILES="$PROFILES,backup"
      fi
    fi
    case $PROFILES in
      *backup*) ;;
      *)
        say ""
        say "WARNING: no backup target. The recovery phrase restores on-chain funds only."
        say "If this server's disk is lost, funds in open channels can be lost too."
        say "You can add LITESTREAM_* settings and the backup profile to $ENV later." ;;
    esac

    set_env "$ENV.new" COMPOSE_PROFILES "${PROFILES#,}"
    offer_updates "$ENV.new"
  else
    # Non-interactive: COMPOSE_PROFILES must match the chain mode.
    case $(cur ALLOD_CHAIN) in
      bundled|bundled-rest) ;;
      *) p=$(cur COMPOSE_PROFILES | tr ',' '\n' | grep -vx bundled | paste -sd, -)
         set_env "$ENV.new" COMPOSE_PROFILES "$p" ;;
    esac
  fi

  case ",$(cur COMPOSE_PROFILES)," in
    *,backup,*)
      case $(cur LITESTREAM_REPLICA_URL) in
        s3://*) ;;
        *) die "backup profile requires an s3:// replica for cross-host fencing" ;;
      esac
      [ -n "$(cur ALLOD_INSTANCE_ID)" ] \
        || set_env "$ENV.new" ALLOD_INSTANCE_ID "$(secret)"
      ;;
  esac

  # Secrets: generate any left at the example placeholder or empty.
  for k in BITCOIND_RPC_PASS BITCOIND_RO_RPC_PASS; do
    case $(cur "$k") in ''|change-me|change-me-too) set_env "$ENV.new" "$k" "$(secret)" ;; esac
  done
  case ",$(cur COMPOSE_PROFILES)," in *,postgres,*)
    if [ -z "$(cur POSTGRES_PASSWORD)" ]; then
      pw=$(secret)
      set_env "$ENV.new" POSTGRES_PASSWORD "$pw"
      set_env "$ENV.new" ALLOD_DATABASE_URL "postgres://allod:$pw@postgres:5432/allod"
      set_env "$ENV.new" LDK_POSTGRES_URL "postgresql://allod:$pw@postgres:5432"
    fi ;;
  esac

  # Small hosts: leave the OS and the rest of the stack room next to bitcoind.
  case ",$(cur COMPOSE_PROFILES)," in *,bundled,*)
    if [ "$MEM_MB" -gt 0 ] && [ "$MEM_MB" -lt 3072 ] && [ "$(cur BITCOIN_MEMORY_LIMIT)" = 2g ]; then
      set_env "$ENV.new" BITCOIN_MEMORY_LIMIT 1g
    fi ;;
  esac

  # Electrum/Esplora stacks have no bitcoind for the gossip sidecar's funding checks: with
  # "auto" it would wait two minutes for one on every start (and ldk-server for it). Turn
  # them off unless --env-file chose otherwise; switching to a bitcoind later means setting
  # ALLOD_GOSSIP_VERIFY=auto again.
  case $(cur ALLOD_CHAIN) in
    electrum|esplora)
      [ -n "$(cur ALLOD_GOSSIP_VERIFY)" ] || set_env "$ENV.new" ALLOD_GOSSIP_VERIFY false ;;
  esac

  set_env "$ENV.new" ALLOD_VERSION "$VERSION"
  [ "$PROJECT" = allod ] || set_env "$ENV.new" COMPOSE_PROJECT_NAME "$PROJECT"
  mv "$ENV.new" "$ENV"
  chmod 0600 "$ENV"
fi

# --- validate and report -----------------------------------------------------------------

(cd "$DIR" && docker compose config -q) || die "the generated configuration is invalid; check $ENV"

profiles=",$(get_env "$ENV" COMPOSE_PROFILES),"
chain_mode=$(get_env "$ENV" ALLOD_CHAIN)
domain=$(get_env "$ENV" ALLOD_DOMAIN)
lnport=$(get_env "$ENV" ALLOD_LIGHTNING_PORT); lnport=${lnport:-9735}
uibind=$(get_env "$ENV" ALLOD_HTTP_BIND); uibind=${uibind:-127.0.0.1:8029}
uiport=${uibind##*:}

case $profiles in *,bundled,*) need_mem=3500 need_disk=80 ;; *) need_mem=900 need_disk=20 ;; esac
[ "$(get_env "$ENV" BITCOIN_PRUNE)" = 0 ] && case $profiles in *,bundled,*) need_disk=900 ;; esac
[ "$MEM_MB" -ge "$need_mem" ] || warn "${MEM_MB} MiB RAM is below the recommended $((need_mem / 1000 + 1)) GB for this setup"
[ "$DISK_GB" -ge "$need_disk" ] || warn "${DISK_GB} GiB free is below the recommended $need_disk GB for this setup"

# An update's own stack holds these ports already.
busy=
if [ "$EXISTING" = 0 ]; then
  for p in $uiport $lnport $(case $profiles in *,https,*) echo 80 443 ;; esac); do
    port_busy "$p" && busy="$busy $p"
  done
fi
[ -z "$busy" ] || warn "port(s)$busy already in use on this host; free them, or choose others in $ENV (ALLOD_HTTP_BIND, ALLOD_LIGHTNING_PORT, CADDY_HTTP_PORT, CADDY_HTTPS_PORT)"

if [ "$ROOTLESS" = 1 ]; then
  case $profiles in *,https,*)
    low=$(cat /proc/sys/net/ipv4/ip_unprivileged_port_start 2>/dev/null || echo 1024)
    if [ "$low" -gt 80 ]; then
      warn "rootless Docker cannot publish ports 80/443 (unprivileged ports start at $low). Allow it with:"
      warn "  echo 'net.ipv4.ip_unprivileged_port_start=80' | sudo tee /etc/sysctl.d/90-allod.conf && sudo sysctl --system"
    fi ;;
  esac
fi

host=$(hostname -f 2>/dev/null || hostname)
cat >&2 <<EOF

Allod $VERSION is configured in $DIR (stack "$PROJECT", $chain_mode chain source).
  Settings: $ENV (mode 0600; keep it private, it holds RPC passwords)

Start the stack:
  cd $DIR
  docker compose pull
  docker compose up -d

Check it:
  docker compose ps
  docker compose logs -f allod ldk-server

The containers restart on their own after a reboot (restart: unless-stopped).
Stop with: docker compose down   (keeps all data in Docker volumes)
EOF
if [ "$ROOTLESS" = 1 ]; then
  cat >&2 <<EOF
With rootless Docker, the daemon must start at boot without a login:
  systemctl --user enable docker && sudo loginctl enable-linger $ME
EOF
fi

case $profiles in *,bundled,*)
  cat >&2 <<EOF

Bitcoin Core downloads the blockchain first (hours to days). You can finish setup in
the web UI meanwhile; wallet screens unlock once the node is synced.
EOF
esac

say ""
https_on=; case $profiles in *,https,*) https_on=1 ;; esac
say "Open the web UI to finish setup (owner sign-in and recovery phrase):"
if [ -n "$domain" ]; then
  say "  docker compose exec allod allod setup-link --base-url https://$domain"
  say "  (once DNS points here; Caddy fetches the certificate on first start)"
fi
say "  SSH tunnel: ssh -L $uiport:127.0.0.1:$uiport $ME@$host"
say "  then: docker compose exec allod allod setup-link --base-url http://127.0.0.1:$uiport"
case $profiles in *,tor,*)
  say "  Tor: after start, the onion address is in:"
  say "    docker compose exec tor cat /var/lib/tor/services/allod/hostname" ;;
esac

say ""
say "Firewall: allow SSH, Lightning P2P${https_on:+ and HTTP/HTTPS}. With ufw, for example:"
u="${SUDO:+sudo }ufw allow"
say "  $u 22/tcp && $u $lnport/tcp${https_on:+ && $u 80/tcp && $u 443}"
say "Docker publishes ports past ufw's rules, so also check your provider's firewall."
