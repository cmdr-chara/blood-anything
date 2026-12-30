# A function can set REPLY. Its stdout and stderr remain independent streams.
readonly ba_source="$1" ba_name="$2" ba_output="$3"
shift 3
source "$ba_source" </dev/null || exit 125
declare -F "$ba_name" >/dev/null || exit 125
unset REPLY
"$ba_name" "$@" </dev/null
status=$?
printf '%s\n%s' "$status" "${REPLY-}" > "$ba_output"
