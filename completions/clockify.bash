# Bash completion for clockify
# Source this file or place it in /etc/bash_completion.d/clockify

_clockify() {
    local cur prev words cword
    _init_completion 2>/dev/null || {
        COMPREPLY=()
        cur="${COMP_WORDS[COMP_CWORD]}"
        prev="${COMP_WORDS[COMP_CWORD-1]}"
        words=("${COMP_WORDS[@]}")
        cword=$COMP_CWORD
    }

    local subcommands="show-projects create-report create-default-entries create-timeentry show-entries create-config summary weekly lint time-budget mirror-kimai"
    local months="January February March April May June July August September October November December current last"
    local days="today yesterday tomorrow monday tuesday wednesday thursday friday"

    # Find which subcommand (if any) is already present
    local subcommand=""
    local i
    for ((i = 1; i < cword; i++)); do
        case "${words[i]}" in
            show-projects|create-report|create-default-entries|create-timeentry|show-entries|create-config|summary|weekly|lint|time-budget|mirror-kimai)
                subcommand="${words[i]}"
                break
                ;;
        esac
    done

    if [[ -z "$subcommand" ]]; then
        case "$cur" in
            -*) COMPREPLY=($(compgen -W "--no-cache --verbose --help --version" -- "$cur")) ;;
            *)  COMPREPLY=($(compgen -W "$subcommands" -- "$cur")) ;;
        esac
        return
    fi

    case "$subcommand" in
        show-projects|create-config)
            COMPREPLY=($(compgen -W "--no-cache --verbose --help" -- "$cur"))
            ;;
        create-report)
            case "$prev" in
                --month)  COMPREPLY=($(compgen -W "$months" -- "$cur")) ;;
                --year)   COMPREPLY=() ;;
                --output) COMPREPLY=($(compgen -f -- "$cur")) ;;
                *)        COMPREPLY=($(compgen -W "--month --year --output --no-cache --verbose --help" -- "$cur")) ;;
            esac
            ;;
        create-default-entries)
            case "$prev" in
                --day)   COMPREPLY=($(compgen -W "$days" -- "$cur")) ;;
                --start) COMPREPLY=() ;;
                *)       COMPREPLY=($(compgen -W "--day --start --no-cache --verbose --help" -- "$cur")) ;;
            esac
            ;;
        create-timeentry)
            case "$prev" in
                --day)   COMPREPLY=($(compgen -W "$days" -- "$cur")) ;;
                --start) COMPREPLY=($(compgen -W "next" -- "$cur")) ;;
                --time)  COMPREPLY=($(compgen -W "30m 1h 90m 2h" -- "$cur")) ;;
                *)       COMPREPLY=($(compgen -W "--day --time --start --break --force --no-cache --verbose --help" -- "$cur")) ;;
            esac
            ;;
        show-entries)
            case "$prev" in
                --day) COMPREPLY=($(compgen -W "$days" -- "$cur")) ;;
                *)     COMPREPLY=($(compgen -W "--day --no-cache --verbose --help" -- "$cur")) ;;
            esac
            ;;
        summary|lint)
            case "$prev" in
                --month) COMPREPLY=($(compgen -W "$months" -- "$cur")) ;;
                --year)  COMPREPLY=() ;;
                *)       COMPREPLY=($(compgen -W "--month --year --no-cache --verbose --help" -- "$cur")) ;;
            esac
            ;;
        weekly)
            case "$prev" in
                --month) COMPREPLY=($(compgen -W "$months" -- "$cur")) ;;
                --year)  COMPREPLY=() ;;
                *)       COMPREPLY=($(compgen -W "current last --month --year --no-cache --verbose --help" -- "$cur")) ;;
            esac
            ;;
        mirror-kimai)
            case "$prev" in
                --month) COMPREPLY=($(compgen -W "$months" -- "$cur")) ;;
                --year)  COMPREPLY=() ;;
                *)       COMPREPLY=($(compgen -W "--month --year --dry-run --no-cache --verbose --help" -- "$cur")) ;;
            esac
            ;;
        time-budget)
            case "$prev" in
                --id) COMPREPLY=($(compgen -W "current prev previous next" -- "$cur")) ;;
                *)    COMPREPLY=($(compgen -W "--list --id --no-cache --verbose --help" -- "$cur")) ;;
            esac
            ;;
    esac
}

complete -F _clockify clockify
