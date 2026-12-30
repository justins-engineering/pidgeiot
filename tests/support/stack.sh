# shellcheck shell=bash
# Starts, watches and stops the test stack. Sourced by scripts/test, which sets ROOT and die().

STATE=$ROOT/target/test-stack
TOOLS=$ROOT/target/test-tools
PAGES=$ROOT/target/dx/fancier/release/web/public
LOCK=${XDG_RUNTIME_DIR:-/tmp}/pidgeiot-test-stack.lock

BOOT_ID=/proc/sys/kernel/random/boot_id

# In the order they start.
PARTS=(postgresd kratos mailslurper greptimedb stub backend dashboard)
declare -A PORTS=(
  [postgresd]=15432
  [kratos]='14433 14434'
  [mailslurper]='14437 14436 11025'
  [greptimedb]=14000
  [stub]=14242
  [backend]=18787
  [dashboard]=14455
)
# Seconds a part may take until it gives a real answer. The backend compiles first.
declare -A LIMITS=(
  [postgresd]=60 [kratos]=60 [mailslurper]=60 [greptimedb]=60 [stub]=10 [backend]=600
  [dashboard]=60
)
# dx renders the public pages through a server on this port while it builds.
PRERENDER_PORT=9999

# The dashboard build rewrites these tracked files.
REWRITTEN=(
  ':!dovecote/generated/oss-licenses.md'
  ':!fancier/generated/oss-licenses.md'
  ':!fancier/public/favicon.ico'
  ':!fancier/public/assets/error-shim.js'
)

# What this run started, and so what it has to stop.
STARTED=()
# Parts that were up before this run and are being restarted. They stay up when it ends.
RESTARTED=()
# Whether this run wrote the settings files for a stack that is not up yet.
PREPARED=
STACK_SECONDS=0
# Set while a started process is not on record yet, and the exit code of a signal in that moment.
UNRECORDED=
INTERRUPTED=
# Processes that a record named and that were not ours to end.
LEFT_ALONE=()

# One run at a time may start or stop a part, whichever checkout it is in.
lock() {
  # Opening it again would let go of a lock already held.
  { : >&9; } 2>/dev/null || exec 9>"$LOCK"
  if ! flock -n 9; then
    echo 'Waiting for another scripts/test to finish starting or stopping the test stack'
    flock 9
  fi
}

unlock() {
  flock -u 9
}

# Compose wants the password in every command, those that make no container included.
compose() {
  TEST_POSTGRES_PASSWORD=${TEST_POSTGRES_PASSWORD:-unset} \
    docker compose -p pidgeiot-test -f "$ROOT/infra/docker-compose.test.yml" "$@"
}

is_container() {
  case $1 in
  stub | backend | dashboard) return 1 ;;
  esac
}

# Puts the start time of a live process, which tells it from a later one with the same pid, into
# START_TIME. It starts no program of its own, since Ctrl-C would end that one too.
start_time() {
  local stat
  START_TIME=
  { read -r stat <"/proc/$1/stat"; } 2>/dev/null || return 1
  # The program's name comes first, in brackets, and may hold spaces.
  read -ra stat <<<"${stat##*) }"
  [ "${stat[0]}" != Z ] && START_TIME=${stat[19]}
}

live_pid() {
  local part pid started
  [ -f "$STATE/pids" ] || return 1
  while read -r part pid started _; do
    if [ "$part" = "$1" ] && start_time "$pid" && [ "$START_TIME" = "$started" ]; then
      echo "$pid"
      return
    fi
  done <"$STATE/pids"
  return 1
}

# The live processes of a session, and those with that pid when $2 is "leader" too.
live_processes() {
  # Finding none is a failure to ps.
  { ps -o pid=,stat= -s "$1" ${2:+-p "$1"} || true; } | awk '$2 !~ /^Z/ { print $1 }'
}

# Whether a process carries the mark that start_process gave to what this run started.
is_marked() {
  local run
  [ -s "$STATE/run" ] || return 1
  read -r run <"$STATE/run"
  grep -qsxzF "PIDGEIOT_TEST_STACK_RUN=$run" "/proc/$1/environ"
}

# Puts what is left of a part into OURS, its recorded leader or not, and into STRANGERS what is in
# the session on record but was not started here. $1 = part.
#
# start_process makes the recorded pid a session. Once all of that session has ended the number is
# free, and a stranger may have it. So without our leader only the mark says what is ours.
find_processes() {
  local part pid started boot this_boot process
  OURS=()
  STRANGERS=()
  [ -f "$STATE/pids" ] || return 0
  read -r this_boot <"$BOOT_ID"
  while read -r part pid started boot; do
    [ "$part" = "$1" ] && [ "$boot" = "$this_boot" ] || continue
    if start_time "$pid" && [ "$START_TIME" = "$started" ]; then
      # The pid too: until setsid has run, the process is still in the session of its parent.
      mapfile -t OURS < <(live_processes "$pid" leader)
      continue
    fi
    for process in $(live_processes "$pid"); do
      if is_marked "$process"; then OURS+=("$process"); else STRANGERS+=("$process"); fi
    done
  done <"$STATE/pids"
}

# Names the processes in STRANGERS. $1 = part.
name_strangers() {
  local process
  [ ${#STRANGERS[@]} -gt 0 ] || return 0
  # A process of ours loses its mark a moment before it is gone.
  sleep 0.2
  for process in "${STRANGERS[@]}"; do
    start_time "$process" || continue
    LEFT_ALONE+=("$process")
    echo "scripts/test: left process $process ($(ps -o comm= -p "$process" || true)) alone: it is" \
      "in the session on record for the $1, but this stack did not start it" >&2
  done
}

part_up() {
  if is_container "$1"; then
    [ -n "$(docker ps -q --filter label=com.docker.compose.project=pidgeiot-test \
      --filter "label=com.docker.compose.service=$1")" ]
  else
    live_pid "$1" >/dev/null
  fi
}

anything_up() {
  local part
  for part in "${PARTS[@]}"; do
    if part_up "$part"; then return; fi
  done
  return 1
}

# Every checkout shares the project's name, so one could stop or reuse another's containers.
check_owner() {
  local folders folder
  folders=$(docker ps -a --filter label=com.docker.compose.project=pidgeiot-test \
    --format '{{.Label "com.docker.compose.project.working_dir"}}') ||
    die 3 'docker does not answer'
  while read -r folder; do
    if [ -n "$folder" ] && [ "$folder" != "$ROOT/infra" ]; then
      die 3 "the test stack of ${folder%/infra} is there and holds port ${PORTS[postgresd]}" \
        'and others; take it down from that checkout first'
    fi
  done <<<"$folders"
}

check_ports() {
  local part=$1 port
  shift
  for port in "$@"; do
    [ -z "$(ss -ltnH "sport = :$port")" ] || die 3 "port $port, which $part needs, is taken"
  done
}

# A developer's stack in this same checkout writes the same build folders.
check_developer_stack() {
  local port pid
  for port in 8787 4455; do
    for pid in $(ss -ltnpH "sport = :$port" | grep -o 'pid=[0-9]*' | cut -d= -f2 | sort -u); do
      if [ "$(git -C "/proc/$pid/cwd" rev-parse --show-toplevel 2>/dev/null)" = "$ROOT" ]; then
        die 3 "a development server of this checkout is on port $port; stop it, or use a worktree"
      fi
    done
  done
}

check_tools() {
  local tool
  for tool in docker psql jq curl openssl ss setsid bun python3; do
    command -v "$tool" >/dev/null || die 3 "$tool is not on the PATH"
  done
  node -e 'const [major, minor] = process.versions.node.split(".").map(Number)
    process.exit(major > 22 || (major === 22 && minor >= 19) ? 0 : 1)' ||
    die 3 'wrangler needs Node 22.19 or later on the PATH'
}

# The tags have to stay the ones development uses.
check_images() {
  local ours theirs strangers
  ours=$(compose config --images | sort -u) || die 3 'the test compose file does not parse'
  theirs=$(docker compose -f "$ROOT/infra/docker-compose.yml" config --images | sort -u) ||
    die 3 'infra/docker-compose.yml does not parse'
  strangers=$(comm -23 <(echo "$ours") <(echo "$theirs"))
  [ -z "$strangers" ] || die 3 "infra/docker-compose.yml does not use this image: $strangers"
}

# Every secret of a run has this form, so one search finds them all.
SECRET_PATTERN='test-stack-[0-9a-f]{48}'

new_secret() {
  local random
  random=$(openssl rand -hex 24) || die 3 'openssl could not make a secret'
  printf 'test-stack-%s' "$random"
}

# Only shell builtins touch a secret: on another program's command line any process could read it.
write_settings() {
  local password hook webhook stripe coap
  password=$(new_secret)
  hook=$(new_secret)
  webhook=$(new_secret)
  stripe=$(new_secret)
  coap=$(new_secret)
  (
    umask 077
    mkdir -p "$STATE/logs"
    chmod 700 "$STATE"
    # A log of the stack before this one would mislead.
    rm -f "$STATE/logs/"*
    # The mark of this run's processes. It is no secret.
    cat /proc/sys/kernel/random/uuid >"$STATE/run"
    cat >"$STATE/env" <<SETTINGS
export TEST_API_URL=http://127.0.0.1:18787
export TEST_DASHBOARD_URL=http://localhost:14455
export TEST_KRATOS_URL=http://localhost:14433
export TEST_MAIL_URL=http://127.0.0.1:14437
export TEST_STRIPE_STUB_URL=http://127.0.0.1:14242
export TEST_GREPTIMEDB_URL=http://127.0.0.1:14000
export TEST_POSTGRES_PASSWORD=$password
export TEST_DATABASE_URL=postgres://kratos:$password@127.0.0.1:15432/dovecote?sslmode=disable
export TEST_STRIPE_WEBHOOK_SECRET=$webhook
export TEST_STRIPE_SECRET_KEY=$stripe
export TEST_KRATOS_HOOK_SECRET=$hook
export TEST_COAP_SERVICE_SECRET=$coap
export TEST_FUZZ_CASES=\${TEST_FUZZ_CASES:-64}
export TEST_FUZZ_SEED=\${TEST_FUZZ_SEED:-20261229}
SETTINGS
    # start_part names this file to wrangler, which then reads no other.
    rm -f "$ROOT/dovecote/.dev.vars.test"
    cat >"$ROOT/dovecote/.dev.vars.test" <<SETTINGS
KRATOS_HOOK_SECRET=$hook
STRIPE_WEBHOOK_SECRET=$webhook
STRIPE_SECRET_KEY=$stripe
COAP_SERVICE_SECRET=$coap
SETTINGS
  )
}

# Writes the settings when nothing is up, reads them, and refuses an outside address in them.
prepare_stack() {
  check_tools
  check_owner
  if ! anything_up; then
    # What an interrupted run left would not match the new secrets.
    remove_stack
    write_settings
    PREPARED=yes
  fi
  [ -f "$STATE/env" ] ||
    die 3 "part of the test stack is up without $STATE/env; run scripts/test down first"
  # shellcheck source=/dev/null
  . "$STATE/env"
  (
    cd "$ROOT"
    CLOUDFLARE_HYPERDRIVE_LOCAL_CONNECTION_STRING_YugabyteDB=$TEST_DATABASE_URL \
      python3 tests/support/check-addresses.py dovecote/wrangler.toml dovecote/.dev.vars.test \
      fancier/wrangler.toml fancier/.env.test
  ) || die 3 'the address check refused the test settings'
}

# The test stack's kratos.yml, made from the real one so that the two cannot drift apart.
write_kratos_config() {
  local folder=$STATE/kratos config setting
  # Kratos runs as a user of its own, so the mounted folder is open and its parent is not.
  mkdir -p "$folder"
  chmod 755 "$folder"
  config=$(sed -E \
    -e 's#(localhost|127\.0\.0\.1):4455#\1:14455#g' \
    -e 's#(localhost|127\.0\.0\.1):4433#\1:14433#g' \
    -e 's#127\.0\.0\.1:4434#127.0.0.1:14434#g' \
    -e 's#127\.0\.0\.1:5432#127.0.0.1:15432#g' \
    -e 's#@mailslurper:1025#@127.0.0.1:11025#' \
    -e 's#host\.docker\.internal:8787#127.0.0.1:18787#g' \
    -e 's#^( +value: ).*#\1HOOK_SECRET#' \
    -e 's#^  public:$#&\n    host: 127.0.0.1\n    port: 14433#' \
    -e 's#^  admin:$#&\n    host: 127.0.0.1\n    port: 14434#' \
    -e '/^    password:$/,/enabled: true$/ s#^( +)enabled: true$#&\n\1config:\n\1  PWNED#' \
    -e 's#PWNED#haveibeenpwned_enabled: false#' \
    -e 's#^  level: .*#  level: info#' \
    -e 's#^  leak_sensitive_values: .*#  leak_sensitive_values: false#' \
    "$ROOT/schemas/kratos/kratos.yml")
  printf '%s\n' "${config//value: HOOK_SECRET/value: $TEST_KRATOS_HOOK_SECRET}" \
    >"$folder/kratos.yml"
  chmod 644 "$folder/kratos.yml"

  if grep -qE ':(4455|4433|4434|8787|5432)\b|mailslurper:1025' "$folder/kratos.yml"; then
    die 3 "the test copy of kratos.yml still names a development address"
  fi
  [ "$(grep -cFf <(echo "value: $TEST_KRATOS_HOOK_SECRET") "$folder/kratos.yml")" = 3 ] ||
    die 3 'the test copy of kratos.yml does not hold the hook secret three times'
  [ "$(grep -c '^    host: 127\.0\.0\.1$' "$folder/kratos.yml")" = 2 ] ||
    die 3 'the test copy of kratos.yml does not bind both ports to loopback'
  for setting in '    port: 14433' '    port: 14434' '        haveibeenpwned_enabled: false' \
    '  level: info' '  leak_sensitive_values: false'; do
    grep -qxF -- "$setting" "$folder/kratos.yml" ||
      die 3 "the test copy of kratos.yml lacks this line: $setting"
  done
}

# One checksum over the files a build reads: the tracked ones and the new ones git would track.
checksum() {
  # A file deleted but not yet committed is still listed. Its missing line changes the result.
  git -C "$ROOT" ls-files -coz --exclude-standard -- "$@" "${REWRITTEN[@]}" |
    (cd "$ROOT" && LC_ALL=C sort -zu | xargs -0 sha256sum 2>/dev/null || true) |
    sha256sum
}

stub_sum() {
  checksum tests/support/stripe-stub.mjs
}

backend_sum() {
  checksum dovecote capsules Cargo.toml Cargo.lock
}

dashboard_sum() {
  checksum . ':!dovecote/src' ':!tests' ':!scripts' ':!infra' ':!.github' ':!.githooks'
}

same_sum() {
  [ "$2" = "$(cat "$ROOT/target/test-stack-$1.sum" 2>/dev/null)" ]
}

inputs_changed() {
  case $1 in
  stub | backend | dashboard) ! same_sum "$1" "$("$1_sum")" ;;
  *) return 1 ;;
  esac
}

# Handles a signal. Ending the run before a new process is on record would leave that one behind.
interrupt() {
  if [ -n "$UNRECORDED" ]; then
    INTERRUPTED=$1
  else
    exit "$1"
  fi
}

# Its own session, so its pid is also its group's and Ctrl-C does not reach it.
start_process() {
  local part=$1 folder=$2 pid boot run
  shift 2
  # What an earlier start left of the part goes first, since its record goes too.
  stop_part "$part"
  read -r boot <"$BOOT_ID"
  read -r run <"$STATE/run"
  UNRECORDED=yes
  : >"$STATE/logs/$part.log"
  # Appending, so that the process writes on at the right place after redact_logs shortens the file.
  (cd "$folder" && PIDGEIOT_TEST_STACK_RUN=$run exec setsid "$@") \
    </dev/null >>"$STATE/logs/$part.log" 2>&1 9>&- &
  pid=$!
  start_time "$pid" || true
  echo "$part $pid ${START_TIME:-gone} $boot" >>"$STATE/pids"
  UNRECORDED=
  [ -z "$INTERRUPTED" ] || exit "$INTERRUPTED"
}

# The switches stop wrangler's own calls to outside hosts. Without a named file of settings it would
# also take the developer's own from .env.local.
start_wrangler() {
  local part=$1 folder=$2 port=$3 state=$4 settings=$5
  CLOUDFLARE_CF_FETCH_ENABLED=false WRANGLER_SEND_METRICS=false WRANGLER_HIDE_BANNER=true \
    start_process "$part" "$ROOT/$folder" bunx wrangler dev --ip 127.0.0.1 --port "$port" \
    --env test --env-file "$settings" --persist-to "$STATE/$state" \
    --show-interactive-dev-session=false
}

install_packages() {
  (cd "$ROOT/$1" && bun install --frozen-lockfile) >"$STATE/logs/packages-$1.log" 2>&1 9>&- ||
    die 3 "bun install failed in $1; see $STATE/logs/packages-$1.log"
}

# Git ignores this file, and fancier does not compile without it.
make_stylesheet() {
  [ ! -f "$ROOT/fancier/assets/styling/main.css" ] || return 0
  # Joined, because "set -e" does not hold on the left of "||".
  (
    cd "$ROOT/fancier" &&
      bun install --frozen-lockfile &&
      bunx @tailwindcss/cli -i ./assets/tailwind.css -o ./assets/styling/main.css
  ) || die 3 'the stylesheet of the dashboard could not be made'
}

pages_are_ours() {
  grep -qs 'localhost:18787' "$PAGES/index.html"
}

build_dashboard() {
  local sum=$1 log=$STATE/logs/dashboard-build.log
  check_ports 'the dashboard build' "$PRERENDER_PORT"
  echo "Building the dashboard; its log is $log"
  rm -f "$ROOT/target/test-stack-dashboard.sum"
  # The release script tests fancier before it makes the stylesheet that fancier needs.
  (make_stylesheet) >"$log" 2>&1 || die 3 "the stylesheet could not be made; see $log"
  (cd "$ROOT/fancier" && FANCIER_ENV=test DX_TELEMETRY_ENABLED=false TELEMETRY=false \
    ./scripts/build-release.sh) >>"$log" 2>&1 9>&- ||
    die 3 "the dashboard build failed; see $log"
  pages_are_ours || die 3 "the dashboard build does not name the test backend; see $log"
  echo "$sum" >"$ROOT/target/test-stack-dashboard.sum"
}

start_part() {
  local part=$1 sum
  # The ports of a part that is being restarted are free by now, so a taken one is someone else's.
  # shellcheck disable=SC2086
  check_ports "$part" ${PORTS[$part]}
  echo "Starting $part"
  # Compose runs in a subshell: a redirection on the function itself would also hold for the exit
  # trap of an interrupted run, which then has no lock and no screen.
  case $part in
  kratos)
    write_kratos_config
    (compose up -d kratos) >"$STATE/logs/compose-$part.log" 2>&1 9>&- ||
      die 3 "$part did not start; see $STATE/logs/compose-$part.log"
    ;;
  postgresd | mailslurper | greptimedb)
    (compose up -d "$part") >"$STATE/logs/compose-$part.log" 2>&1 9>&- ||
      die 3 "$part did not start; see $STATE/logs/compose-$part.log"
    ;;
  stub)
    sum=$(stub_sum)
    TEST_STRIPE_STUB_PORT=14242 start_process stub "$ROOT" node tests/support/stripe-stub.mjs
    echo "$sum" >"$ROOT/target/test-stack-stub.sum"
    ;;
  backend)
    install_packages dovecote
    sum=$(backend_sum)
    # The build installs worker-build, which must not replace the developer's own copy.
    PATH=$TOOLS/bin:$PATH CARGO_INSTALL_ROOT=$TOOLS \
      CLOUDFLARE_HYPERDRIVE_LOCAL_CONNECTION_STRING_YugabyteDB=$TEST_DATABASE_URL \
      start_wrangler backend dovecote 18787 wrangler .dev.vars.test
    echo "$sum" >"$ROOT/target/test-stack-backend.sum"
    ;;
  dashboard)
    install_packages fancier
    sum=$(dashboard_sum)
    if ! same_sum dashboard "$sum" || ! pages_are_ours; then
      build_dashboard "$sum"
    fi
    start_wrangler dashboard fancier 14455 wrangler-dashboard .env.test
    ;;
  esac
}

# Whether an address answers 200 with a text in its reply.
answers() {
  local reply
  reply=$(curl -s -m 5 --noproxy '*' -w '\n%{http_code}' "$1" 2>/dev/null) || return 1
  [ "${reply##*$'\n'}" = 200 ] && [[ $reply == *"${2:-}"* ]]
}

part_ready() {
  case $1 in
  postgresd)
    PGPASSWORD=$TEST_POSTGRES_PASSWORD psql -X -h 127.0.0.1 -p 15432 -U kratos -d dovecote \
      -c 'select 1 from pigeons limit 1' >/dev/null 2>&1
    ;;
  kratos) answers http://127.0.0.1:14433/health/ready ;;
  mailslurper) answers http://127.0.0.1:14437/mail mailItems ;;
  greptimedb) answers http://127.0.0.1:14000/health ;;
  stub) answers http://127.0.0.1:14242/_stub/health ;;
  # Wrangler answers 503 to everything while it is broken, so an open port proves nothing.
  backend) answers http://127.0.0.1:18787/.well-known/api-catalog linkset ;;
  dashboard) answers http://127.0.0.1:14455/ localhost:18787 ;;
  esac
}

wait_ready() {
  local part=$1 end=$((SECONDS + LIMITS[$1]))
  until part_ready "$part"; do
    if ! part_up "$part"; then
      save_log "$part"
      die 3 "$part stopped while it was starting; see $STATE/logs/$part.log"
    fi
    if ((SECONDS >= end)); then
      save_log "$part"
      die 3 "$part gave no good answer in ${LIMITS[$part]} s; see $STATE/logs/$part.log"
    fi
    sleep 1
  done
}

check_kratos_ports() {
  local port addresses
  for port in ${PORTS[kratos]}; do
    addresses=$(ss -ltnH "sport = :$port" | awk '{ print $4 }' | sort -u)
    [ "$addresses" = "127.0.0.1:$port" ] ||
      die 3 "Kratos has to listen on 127.0.0.1:$port only, and listens on: ${addresses:-nothing}"
  done
}

# Starts what is not running, and restarts the stub, backend or dashboard if its inputs changed.
start_stack() {
  local part missing=() began=$SECONDS
  lock
  prepare_stack
  for part in "${PARTS[@]}"; do
    if ! part_up "$part"; then
      missing+=("$part")
    elif inputs_changed "$part"; then
      echo "The inputs of the $part changed"
      stop_part "$part"
      missing+=("$part")
      RESTARTED+=("$part")
    fi
  done

  if [ ${#missing[@]} -gt 0 ]; then
    check_developer_stack
    check_images
    # All of them before the first one starts.
    for part in "${missing[@]}"; do
      # shellcheck disable=SC2086
      check_ports "$part" ${PORTS[$part]}
    done
    install_packages tests
  fi
  for part in "${missing[@]}"; do
    [[ " ${RESTARTED[*]} " == *" $part "* ]] || STARTED+=("$part")
    start_part "$part"
  done
  for part in "${PARTS[@]}"; do
    wait_ready "$part"
  done
  check_kratos_ports
  RESTARTED=()
  PREPARED=
  [ ${#missing[@]} -eq 0 ] || STACK_SECONDS=$((SECONDS - began))
  unlock
}

# The folders whose files a failed run on GitHub hands to anyone: the logs and this run's own.
log_folders() {
  local folder
  for folder in "$STATE/logs" "${RUN:-}"; do
    if [ -n "$folder" ] && [ -d "$folder" ]; then echo "$folder"; fi
  done
}

# Kratos logs the header that carries the hook secret. The files are changed in place, because a
# part that stays up still writes to its own.
redact_logs() {
  local folders
  mapfile -t folders < <(log_folders)
  [ ${#folders[@]} -gt 0 ] || return 0
  { LC_ALL=C grep -rlZE "$SECRET_PATTERN" "${folders[@]}" || true; } |
    xargs -0r python3 -I -c '
import re, sys
for name in sys.argv[2:]:
  try:
    with open(name, "r+b") as file:
      text = re.sub(sys.argv[1].encode(), b"test-stack-REDACTED", file.read())
      file.seek(0)
      file.write(text)
      file.truncate()
  except OSError:
    pass  # check_logs names the file.
' "$SECRET_PATTERN"
}

check_logs() {
  local folders found status=0
  redact_logs || true
  mapfile -t folders < <(log_folders)
  [ ${#folders[@]} -gt 0 ] || return 0
  found=$(LC_ALL=C grep -rlE "$SECRET_PATTERN" "${folders[@]}") || status=$?
  [ -z "$found" ] || die 3 "a secret of the run is still in: $found"
  # 1 is "not found". Anything else means that a file could not be read.
  [ "$status" -eq 1 ] || die 3 'the logs could not be searched for a secret of the run'
}

# A container's log goes with it, so it is copied out first.
save_log() {
  if is_container "$1" && [ -d "$STATE/logs" ]; then
    compose logs --no-color --no-log-prefix "$1" >"$STATE/logs/$1.log" 2>&1 || true
    redact_logs || true
  fi
}

stop_part() {
  local part=$1
  if is_container "$part"; then
    save_log "$part"
    if [ "$part" = kratos ]; then
      compose rm -sfv kratos kratos-migrate >/dev/null 2>&1
    else
      compose rm -sfv "$part" >/dev/null 2>&1
    fi
    return
  fi
  find_processes "$part"
  if [ ${#OURS[@]} -gt 0 ]; then
    # One of them may end by itself in the meantime.
    kill -TERM "${OURS[@]}" 2>/dev/null || true
    for _ in {1..50}; do
      find_processes "$part"
      [ ${#OURS[@]} -gt 0 ] || break
      sleep 0.2
    done
    [ ${#OURS[@]} -eq 0 ] || kill -KILL "${OURS[@]}" 2>/dev/null || true
  fi
  name_strangers "$part"
  [ ! -f "$STATE/pids" ] || sed -i "/^$part /d" "$STATE/pids"
  redact_logs || true
}

# Takes everything down and forgets it, but for the logs and the built dashboard.
remove_stack() {
  local part
  for part in dashboard backend stub; do
    stop_part "$part"
  done
  for part in postgresd kratos mailslurper greptimedb; do
    if part_up "$part"; then save_log "$part"; fi
  done
  compose down -v >/dev/null 2>&1 || die 3 'docker compose could not take the containers down'
  rm -f "$ROOT/dovecote/.dev.vars.test"
  if [ -d "$STATE" ]; then
    find "$STATE" -mindepth 1 -maxdepth 1 ! -name logs -exec rm -rf {} +
  fi
}

stop_started() {
  local index part
  [ ${#STARTED[@]} -gt 0 ] || [ ${#RESTARTED[@]} -gt 0 ] || [ -n "$PREPARED" ] || return 0
  lock
  if [ ${#STARTED[@]} -lt ${#PARTS[@]} ]; then
    for ((index = ${#PARTS[@]} - 1; index >= 0; index--)); do
      part=${PARTS[index]}
      # A restarted part is still listed only if its restart failed.
      if [[ " ${STARTED[*]} ${RESTARTED[*]} " == *" $part "* ]]; then stop_part "$part"; fi
    done
  fi
  if [ ${#STARTED[@]} -eq ${#PARTS[@]} ] || ! anything_up; then
    remove_stack
  fi
  STARTED=()
  RESTARTED=()
  PREPARED=
  unlock
}

# A process this checkout did not record is not ours to end, but it still holds its port.
check_ports_free() {
  local part port pid held=()
  for part in "${PARTS[@]}"; do
    for port in ${PORTS[$part]}; do
      [ -n "$(ss -ltnH "sport = :$port")" ] || continue
      pid=$(ss -ltnpH "sport = :$port" | grep -o 'pid=[0-9]*' | sort -u | paste -sd ' ' || true)
      held+=("port $port of the $part is still held by ${pid:-a process of another user};")
    done
  done
  [ ${#held[@]} -eq 0 ] || die 3 "${held[@]}" 'end it by hand'
}

take_down() {
  lock
  check_owner
  remove_stack
  check_ports_free
  check_logs
  [ ${#LEFT_ALONE[@]} -eq 0 ] ||
    die 3 "the test stack is down, but for what was left alone: ${LEFT_ALONE[*]}"
  unlock
}

print_status() {
  local part state log
  check_owner
  for part in "${PARTS[@]}"; do
    state=down
    if part_up "$part"; then state=up; fi
    log=$STATE/logs/$part.log
    if is_container "$part" && [ "$state" = up ]; then
      log="docker logs pidgeiot-test-$part-1"
    fi
    printf '%-12s %-5s %-18s %s\n' "$part" "$state" "${PORTS[$part]// /,}" "$log"
  done
}
