#!/bin/sh
# Runs a command as Claude and not as the owner of this computer: what `gh` writes and `git push` sends is
# by aigent-claude[bot], and a commit has it as its author.
#
#   sh .githooks/scripts/as-claude.sh gh pr create --body-file plan.md
#   sh .githooks/scripts/as-claude.sh git commit --file message.txt
#   sh .githooks/scripts/as-claude.sh git push origin next
#
# The key of the application is in the keychain, encoded in base64 as the item `aigent-claude`. What the
# application may do is in its settings on GitHub: https://github.com/settings/apps/aigent-claude/permissions
#
# Agents have to use it, see .claude/hooks/only-as-claude.ts.
set -eu

app=aigent-claude

# Sets GH_TOKEN to a token of the application, which is good for an hour.
take_token() {
    folder=$(mktemp -d)
    trap 'rm -rf "$folder"' EXIT
    security find-generic-password -s "$app" -w | base64 --decode >"$folder/key.pem"
    id=$(gh api "apps/$app" --jq .id)
    installation=$(gh token installations --key "$folder/key.pem" --app-id "$id" | jq '.[0].id')
    GH_TOKEN=$(gh token generate --key "$folder/key.pem" --app-id "$id" --installation-id "$installation" | jq -r .token)
    rm -rf "$folder"
    export GH_TOKEN
}

case ${1:-} in
    git)
        # The number is that of the user aigent-claude[bot], GitHub knows the author by it.
        number=$(gh api "users/$app%5Bbot%5D" --jq .id)
        GIT_AUTHOR_NAME="${app}[bot]"
        GIT_AUTHOR_EMAIL="$number+${app}[bot]@users.noreply.github.com"
        GIT_COMMITTER_NAME=$GIT_AUTHOR_NAME
        GIT_COMMITTER_EMAIL=$GIT_AUTHOR_EMAIL
        export GIT_AUTHOR_NAME GIT_AUTHOR_EMAIL GIT_COMMITTER_NAME GIT_COMMITTER_EMAIL
        case " $* " in
            *" push "*)
                take_token
                shift
                # The empty one drops the keychain, which has the login of the owner.
                # shellcheck disable=SC2016 # The variable is for the shell that git starts.
                set -- git -c credential.helper= \
                    -c 'credential.helper=!f() { echo username=x-access-token; echo "password=$GH_TOKEN"; }; f' \
                    "$@"
                ;;
        esac
        ;;
    gh) take_token ;;
    *)
        echo "as-claude: only for gh and git" >&2
        exit 1
        ;;
esac
"$@"
