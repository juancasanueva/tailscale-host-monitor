
(set -o pipefail) 2>/dev/null && set -o pipefail
echo "@@HOST@@"
hostname
nproc 2>/dev/null || grep -c ^processor /proc/cpuinfo 2>/dev/null || echo 1
cat /proc/loadavg
cat /proc/uptime
echo "@@STAT@@"
head -n 1 /proc/stat 2>/dev/null || true
echo "@@SYS@@"
printf 'KERNEL=%s
' "$(uname -r 2>/dev/null || true)"
printf 'OS=%s
' "$(sed -n 's/^PRETTY_NAME=//p' /etc/os-release 2>/dev/null | head -n 1 | tr -d '"')"
TEMP_RAW=""
for hw in $(ls /sys/class/hwmon 2>/dev/null); do
  hw="/sys/class/hwmon/$hw"
  [ -r "$hw/name" ] && [ -r "$hw/temp1_input" ] || continue
  case "$(cat "$hw/name" 2>/dev/null)" in
    k10temp|coretemp|zenpower|cpu_thermal|x86_pkg_temp|soc_thermal|acpitz)
      TEMP_RAW=$(cat "$hw/temp1_input" 2>/dev/null || true)
      [ -n "$TEMP_RAW" ] && break
      ;;
  esac
done
if [ -z "$TEMP_RAW" ] && [ -r /sys/class/thermal/thermal_zone0/temp ]; then
  TEMP_RAW=$(cat /sys/class/thermal/thermal_zone0/temp 2>/dev/null || true)
fi
printf 'TEMP=%s
' "$TEMP_RAW"
if command -v systemctl >/dev/null 2>&1; then
  systemctl --failed --no-legend --plain 2>/dev/null | awk 'NF>0 {print "FAILED=" $1}' | head -n 16 || true
fi
echo "@@MEMINFO@@"
cat /proc/meminfo 2>/dev/null || true
echo "@@MEM@@"
free -b 2>/dev/null | sed -n "2p;3p" || true
echo "@@DISK@@"
DF_ARGS="-B1 --output=source,fstype,target,size,used,avail -x tmpfs -x devtmpfs -x overlay -x squashfs -x iso9660 -x efivarfs -x devpts -x fuse.lxcfs -x autofs"
(timeout 4 df $DF_ARGS 2>/dev/null || df -l $DF_ARGS 2>/dev/null) | tail -n +2 || true
echo "@@NET@@"
tail -n +3 /proc/net/dev 2>/dev/null || true
exec 3>&1
T_LIMITED=""
late() { [ -n "$T_LIMITED" ] && { [ "$1" -eq 124 ] || [ "$1" -eq 137 ] || [ "$1" -eq 143 ]; }; }
t_name() {
  [ "$1" = sudo ] && shift
  [ "$1" = -n ] && shift
  case "${1##*/}" in virsh) echo kvm ;; *) echo "${1##*/}" ;; esac
}
t_mark() {
  t_status="$1"
  shift
  if late "$t_status"; then printf '\n@@TIMEOUT %s@@\n' "$(t_name "$@")" >&3; fi
  return "$t_status"
}
if command -v timeout >/dev/null 2>&1 && timeout -k 2 5 true >/dev/null 2>&1; then
  T_LIMITED=1
  t() { timeout -k 2 5 "$@" 3>&-; t_mark $? "$@"; }
elif command -v timeout >/dev/null 2>&1 && timeout 5 true >/dev/null 2>&1; then
  T_LIMITED=1
  t() { timeout 5 "$@" 3>&-; t_mark $? "$@"; }
else
  t() { "$@" 3>&-; }
fi
dump_engine() {
  bin="$1"
  prefix="$2"
  echo "@@"${prefix}"_PS@@"
  [ -n "$bin" ] && t $bin ps --all --format "{{json .}}" 2>/dev/null || true
  echo "@@"${prefix}"_STATS@@"
  [ -n "$bin" ] && t $bin stats --no-stream --format "{{json .}}" 2>/dev/null || true
  echo "@@"${prefix}"_INSPECT@@"
  ids=$([ -n "$bin" ] && t $bin ps -aq 2>/dev/null || true)
  if [ -n "$ids" ]; then
    t $bin inspect --format '{"Name":{{json .Name}},"Restarts":{{.RestartCount}},"StartedAt":{{json .State.StartedAt}},"Status":{{json .State.Status}},"OOM":{{.State.OOMKilled}},"Health":{{if .State.Health}}{{json .State.Health.Status}}{{else}}"none"{{end}}}' $ids 2>/dev/null || true
  fi
}
DOCKER=""
if command -v docker >/dev/null 2>&1; then
  if t docker version >/dev/null 2>&1; then DOCKER="docker"
  elif late $?; then :
  elif t sudo -n docker version >/dev/null 2>&1; then DOCKER="sudo -n docker"; fi
fi
PODMAN=""
if command -v podman >/dev/null 2>&1; then
  if [ "$(id -u)" -eq 0 ]; then PODMAN="podman"
  else
    podman_ids=$(t podman ps -aq 2>/dev/null)
    podman_status=$?
    if [ -n "$podman_ids" ]; then PODMAN="podman"
    elif late "$podman_status"; then :
    elif t sudo -n podman version >/dev/null 2>&1; then PODMAN="sudo -n podman"
    elif t podman version >/dev/null 2>&1; then PODMAN="podman"; fi
  fi
fi
if [ -n "$DOCKER" ] && t $DOCKER info 2>/dev/null | grep -qi podman; then
  [ -n "$PODMAN" ] || PODMAN="$DOCKER"
  DOCKER=""
fi
dump_engine "$DOCKER" DOCKER
dump_engine "$PODMAN" PODMAN
dump_kvm_uri() {
  uri="$1"
  command -v virsh >/dev/null 2>&1 || return 1
  bin=""
  if t virsh -c "$uri" domstats --state >/dev/null 2>&1; then bin="virsh"
  elif late $?; then :
  elif t sudo -n virsh -c "$uri" domstats --state >/dev/null 2>&1; then bin="sudo -n virsh"
  fi
  [ -n "$bin" ] || return 1
  stats=$(t $bin -c "$uri" domstats --state --balloon --vcpu 2>/dev/null)
  [ -n "$stats" ] || return 1
  echo "URI: $uri"
  printf '%s
' "$stats"
  return 0
}
echo "@@KVM@@"
dump_kvm_uri qemu:///system || true
dump_kvm_uri qemu:///session || true
echo "@@PVE_QM@@"
if command -v qm >/dev/null 2>&1; then
  t qm list 2>/dev/null || late $? || t sudo -n qm list 2>/dev/null || true
fi
echo "@@PVE_PCT@@"
if command -v pct >/dev/null 2>&1; then
  t pct list 2>/dev/null || late $? || t sudo -n pct list 2>/dev/null || true
fi
echo "@@END@@"
