# The program `docker` of a job of azci: docker_run.rs fills in the tables. It is sourced by the shell of a step.
export AZCI_DOCKER="$PWD"

azci_docker_no() {
  printf 'azci docker: %s\n' "$*" >&2
  # a script can hide the message and the code: the result of the step says it
  printf '%s\n' "$*" >> "$AZCI_DOCKER/@REFUSED@" || :
  return 125
}

# What is worth a word in the result of the step too.
azci_docker_note() {
  printf 'azci docker: note: %s\n' "$*" >&2
  printf '%s\n' "$*" >> "$AZCI_DOCKER/@NOTES@" || :
}

# Whether the long flag $1 takes a word, and what it does.
azci_docker_what() {
  azci_why=
  case $1 in
@FLAGS@
    *) azci_docker_no "--$1 is not a flag of docker run that is known here"; return ;;
  esac
}

azci_docker_letter() {
  case $1 in
@LETTERS@
    *) azci_docker_no "-$1 is not a flag of docker run that is known here"; return ;;
  esac
}

# The flag $1 with the value $2.
azci_docker_put() {
  case $azci_does in
    volume) azci_docker_volume "$2" ;;
    mount) azci_docker_mount "$2" ;;
    env) azci_docker_env "$2" ;;
    file)
      local azci_line
      [ -f "$2" ] || { azci_docker_no "--env-file $2 is not a file"; return; }
      while IFS= read -r azci_line || [ -n "$azci_line" ]; do
        azci_line=${azci_line%$'\r'}
        case $azci_line in ''|'#'*) continue ;; esac
        azci_docker_env "$azci_line" || return
      done < "$2"
      ;;
    folder) azci_folder=$2 ;;
    entry) azci_entry=$2 azci_entered=1 ;;
    input) azci_input=1 ;;
    space) case $2 in host|container:*) azci_docker_no "--$1 $2 @KERNEL@"; return ;; esac ;;
    no) azci_docker_no "--$1 $azci_why"; return ;;
  esac
}

# Reads the flags in front of the image, and says in azci_used how many words they are.
azci_docker_flags() {
  local azci_flag azci_value azci_given azci_rest azci_all=$# azci_takes azci_does azci_why
  while [ $# -gt 0 ]; do
    case $1 in
      --) shift; break ;;
      --?*)
        azci_flag=${1#--} azci_value= azci_given=
        case $azci_flag in *=*) azci_value=${azci_flag#*=} azci_flag=${azci_flag%%=*} azci_given=1 ;; esac
        azci_docker_what "$azci_flag" || return
        if [ "$azci_takes" = 1 ]; then
          if [ -z "$azci_given" ]; then
            [ $# -gt 1 ] || { azci_docker_no "$1 needs a value"; return; }
            azci_value=$2
            shift
          fi
        else
          case $azci_value in
            ''|1|t|T|true|TRUE|True) azci_value= ;;
            0|f|F|false|FALSE|False) shift; continue ;;
            *) azci_docker_no "--$azci_flag=$azci_value: true or false"; return ;;
          esac
        fi
        shift
        azci_docker_put "$azci_flag" "$azci_value" || return
        ;;
      -?*)
        azci_rest=${1#-}
        shift
        while [ -n "$azci_rest" ]; do
          azci_value=${azci_rest%"${azci_rest#?}"}
          azci_rest=${azci_rest#?}
          azci_docker_letter "$azci_value" || return
          azci_docker_what "$azci_flag" || return
          if [ "$azci_takes" = 1 ]; then
            if [ -n "$azci_rest" ]; then
              azci_value=${azci_rest#=}
            else
              [ $# -gt 0 ] || { azci_docker_no "-$azci_value needs a value"; return; }
              azci_value=$1
              shift
            fi
            azci_rest=
          else
            azci_value=
          fi
          azci_docker_put "$azci_flag" "$azci_value" || return
        done
        ;;
      *) break ;;
    esac
  done
  azci_used=$((azci_all - $#))
}

# SRC:DST, SRC:DST:OPTIONS, or DST alone.
azci_docker_volume() {
  local azci_src= azci_dst=$1 azci_name azci_other
  case $1 in
    *:*)
      azci_src=${1%%:*} azci_dst=${1#*:} azci_dst=${azci_dst%%:*}
      [ -n "$azci_src" ] || { azci_docker_no "-v $1 names no folder in front of the :"; return; }
      ;;
  esac
  case $azci_dst in /*) ;; *) azci_docker_no "-v $1: the folder in the container begins with a /"; return ;; esac
  azci_dst=${azci_dst%/}
  [ -n "$azci_dst" ] || { azci_docker_no "-v $1: a folder of the container and not its root"; return; }
  if [ -z "$azci_src" ]; then
    mkdir -p -- "$azci_dst" || return 125
    return 0
  fi
  case $azci_src in
    */docker.sock|*/podman.sock) azci_docker_no "-v $1: there is no Docker that could be asked over $azci_src"; return ;;
    /*|./*|../*|.|..) azci_src=$(realpath -m -- "$azci_src") || return 125 ;;
    *[!A-Za-z0-9_.-]*) azci_docker_no "-v $1: $azci_src is no folder (./$azci_src is one) and no name of a volume"; return ;;
    *) azci_src=$AZCI_DOCKER/@VOLUMES@/$azci_src ;;
  esac
  case $azci_src/ in
    "$AZCI_DOCKER"/*|/tmp/*|"${HOME:-/work}"/*) ;;
    *) azci_docker_no "-v $1 gives a folder outside of the job"; return ;;
  esac
  [ -e "$azci_src" ] || mkdir -p -- "$azci_src" || return 125
  if [ "$(realpath -m -- "$azci_dst")" != "$azci_src" ]; then
    azci_name=/tmp/.azci-docker/${azci_dst//\//_}
    if [ -L "$azci_dst" ]; then
      # two containers at the same time, each with a folder of its own at this place
      for azci_other in "$azci_name".*; do
        [ ! -e "$azci_other" ] || { azci_docker_no "-v $1: another container that runs now has another folder at $azci_dst"; return; }
      done
      rm -f -- "$azci_dst" || return 125
    elif [ -d "$azci_dst" ]; then
      rmdir -- "$azci_dst" 2>/dev/null || { azci_docker_no "-v $1: $azci_dst has files of its own here"; return; }
    elif [ -e "$azci_dst" ]; then
      azci_docker_no "-v $1: $azci_dst is a file here"
      return
    fi
    mkdir -p -- "${azci_dst%/*}/" && ln -s -- "$azci_src" "$azci_dst" || return 125
    # a link in the folder of the job goes again: the next step would find it
    case $(realpath -m -- "${azci_dst%/*}/")/ in "$AZCI_DOCKER"/*) azci_links+=("$azci_dst") ;; esac
  fi
  mkdir -p /tmp/.azci-docker && : > "/tmp/.azci-docker/${azci_dst//\//_}.$BASHPID.$RANDOM" || return 125
  azci_marks+=("/tmp/.azci-docker/${azci_dst//\//_}.$BASHPID")
}

# type=bind,source=SRC,target=DST
azci_docker_mount() {
  local azci_rest=$1, azci_part azci_kind=volume azci_from= azci_to=
  while [ -n "$azci_rest" ]; do
    azci_part=${azci_rest%%,*} azci_rest=${azci_rest#*,}
    case $azci_part in
      type=*) azci_kind=${azci_part#*=} ;;
      source=*|src=*) azci_from=${azci_part#*=} ;;
      target=*|destination=*|dst=*) azci_to=${azci_part#*=} ;;
    esac
  done
  [ -n "$azci_to" ] || { azci_docker_no "--mount $1 has no target"; return; }
  case $azci_kind in
    bind|volume) azci_docker_volume "${azci_from:+$azci_from:}$azci_to" ;;
    tmpfs) azci_docker_volume "$azci_to" ;;
    *) azci_docker_no "--mount $1: bind, volume and tmpfs are here"; return ;;
  esac
}

# NAME=VALUE, or NAME for the value that the step has. The value goes into no message.
azci_docker_env() {
  local azci_name=${1%%=*}
  case $azci_name in ''|[0-9]*|*[!A-Za-z0-9_]*) azci_docker_no "-e $azci_name is not the name of a variable"; return ;; esac
  case $1 in
    *=*) azci_env+=("$1") ;;
    *)
      # Docker gives on what is exported
      case $(declare -p "$azci_name" 2>/dev/null) in
        "declare -"*x*" $azci_name="*) azci_env+=("$azci_name=${!azci_name}") ;;
      esac
      ;;
  esac
}

# What stands in for the image $1.
azci_docker_image() {
  local azci_name=${1%%@*} azci_tag= azci_asked azci_registry azci_a azci_h
  azci_always= azci_alias= azci_default=() azci_own=()
  case $1 in ''|-*|*[!A-Za-z0-9._/:@-]*) azci_docker_no "not the name of an image: $1"; return ;; esac
  case ${azci_name##*/} in *:*) azci_tag=${azci_name##*:} azci_name=${azci_name%:*} ;; esac
  for azci_registry in @REGISTRIES@; do
    case $azci_name in "$azci_registry"*) azci_name=${azci_name#"$azci_registry"}; break ;; esac
  done
  case $azci_name:$azci_tag in
@IMAGES@
    *) azci_docker_no "no tools of the store stand in for the image $1 (@OWN@ names them)"; return ;;
  esac
  # the version that the tag asks for, as far as both have a number
  azci_asked=${azci_tag%%[!0-9.]*}
  azci_h=$azci_have
  while [ -n "$azci_asked" ] && [ -n "$azci_h" ]; do
    azci_a=${azci_asked%%.*}
    if [ -n "$azci_a" ] && [ "$azci_a" != "${azci_h%%.*}" ]; then
      if [ -n @STRICT@ ]; then
        azci_docker_no "$1 runs as $azci_tools $azci_have, and strict_tags asks for the version of the tag"
        return
      fi
      azci_docker_note "$1 runs as $azci_tools $azci_have"
      break
    fi
    case $azci_asked in *.*) azci_asked=${azci_asked#*.} ;; *) azci_asked= ;; esac
    case $azci_h in *.*) azci_h=${azci_h#*.} ;; *) azci_h= ;; esac
  done
}

azci_docker_run() {
  local IFS=$' \t\n' azci_folder= azci_entry= azci_entered= azci_input= azci_used=0 azci_code=0 azci_word
  local azci_tools= azci_have= azci_first= azci_always= azci_base=/ azci_alias=
  local -a azci_env=() azci_links=() azci_marks=() azci_default=() azci_own=()
  azci_docker_flags "$@" || return
  shift "$azci_used"
  [ $# -gt 0 ] || { azci_docker_no "docker run needs the name of an image"; return; }
  azci_docker_image "$1" || return
  shift
  if [ -n "$azci_entered" ]; then
    [ -z "$azci_entry" ] || set -- "$azci_entry" "$@"
  else
    [ $# -gt 0 ] || set -- ${azci_default[@]+"${azci_default[@]}"}
    if [ -n "$azci_always" ]; then
      set -- "$azci_first" "$@"
    elif [ -n "$azci_first" ]; then
      case ${1-} in -*) set -- "$azci_first" "$@" ;; esac
    fi
  fi
  [ $# -gt 0 ] || { azci_docker_no "there is no command to run"; return; }
  for azci_word in $azci_alias; do
    if [ "${azci_word%%=*}" = "$1" ]; then
      shift
      set -- "${azci_word#*=}" "$@"
      break
    fi
  done
  if [ -n "$azci_input" ]; then
    azci_docker_start "$@" || azci_code=$?
  else
    azci_docker_start "$@" < /dev/null || azci_code=$?
  fi
  for azci_word in ${azci_links[@]+"${azci_links[@]}"}; do rm -f -- "$azci_word"; done
  for azci_word in ${azci_marks[@]+"${azci_marks[@]}"}; do rm -f -- "$azci_word".*; done
  return "$azci_code"
}

# The command itself, in a shell of its own with the variables of the container.
azci_docker_start() (
  set +eu +o pipefail
  trap - EXIT ERR
  for azci_word in $(compgen -e); do
    case $azci_word in AZCI_MISSING) ;; *) unset "$azci_word" 2>/dev/null || export -n "$azci_word" ;; esac
  done
  unset -f docker podman
  export -nf @FUNCTIONS@ 2>/dev/null
  export PATH=@PATH@ HOME=/root HOSTNAME=container
  for azci_word in ${azci_own[@]+"${azci_own[@]}"} ${azci_env[@]+"${azci_env[@]}"}; do export "$azci_word"; done
  mkdir -p -- /root "${azci_folder:-$azci_base}" && cd -- "${azci_folder:-$azci_base}" || { azci_docker_no "the folder ${azci_folder:-$azci_base} cannot be made"; exit 125; }
  unset OLDPWD
  # the folder has the name that the flag gives it, also when it is a link here
  export PWD
  "$@"
)

azci_docker_pull() {
  local azci_tools= azci_have= azci_first= azci_always= azci_base= azci_alias=
  local -a azci_default=() azci_own=()
  while [ $# -gt 0 ]; do
    case $1 in --platform) shift ;; -*) ;; *) azci_docker_image "$1"; return ;; esac
    [ $# -eq 0 ] || shift
  done
  azci_docker_no "docker pull needs the name of an image"
}

# A command that has nothing to do here. A password on the input is read, so that the program that writes it does not fail.
azci_docker_idle() {
  case " $* " in *" --password-stdin "*) cat > /dev/null ;; esac
  case "$1 ${2-}" in "volume create"|"network create") [ $# -lt 3 ] || printf '%s\n' "${!#}" ;; esac
  return 0
}

azci_docker_none() {
  local azci_verb=$1
  shift
  case "$azci_verb $*" in "rm "*-f*|"rm "*--force*) return 0 ;; esac
  # there is nothing to stop; every other command asks for something that a container would have given
  case $azci_verb in stop|kill|rm) ;; *) azci_docker_no "docker $azci_verb: no container goes on beside a step here"; return ;; esac
  printf 'azci docker: docker %s: no container goes on beside a step here\n' "$azci_verb" >&2
  return 1
}

docker() {
  local azci_verb=${1-}
  [ $# -eq 0 ] || shift
  case $azci_verb in
    '') azci_docker_no "docker run IMAGE COMMAND" ;;
@VERBS@
    *) azci_docker_no "docker $azci_verb is not one of the commands that are here: run and pull are" ;;
  esac
}

podman() { docker "$@"; }

# The container of a whole job: IMAGE and its flags. The folders and the variables are those of the shell that calls it.
azci_docker_job() {
  local IFS=$' \t\n' azci_folder= azci_entry= azci_entered= azci_input= azci_used=0 azci_word azci_image=$1
  local azci_tools= azci_have= azci_first= azci_always= azci_base=/ azci_alias=
  local -a azci_env=() azci_links=() azci_marks=() azci_default=() azci_own=()
  shift
  azci_docker_image "$azci_image" || return
  azci_docker_flags "$@" || return
  [ "$azci_used" -eq $# ] || { shift "$azci_used"; azci_docker_no "the options of the container: $1 is not a flag"; return; }
  for azci_word in ${azci_own[@]+"${azci_own[@]}"} ${azci_env[@]+"${azci_env[@]}"}; do export "$azci_word"; done
}

export -f @FUNCTIONS@
