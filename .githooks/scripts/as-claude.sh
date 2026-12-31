#!/bin/sh
# Runs a command as Claude and not as the owner of this computer: what `gh` writes is by
# aigent-claude[bot], and a commit has it as its author.
#
#   sh .githooks/scripts/as-claude.sh gh pr create --body-file plan.md
#   sh .githooks/scripts/as-claude.sh git commit --file message.txt
#
# The key of the application is in the keychain, encoded in base64 as the item `aigent-claude`. A push
# goes on with the login of the owner: the application may not change the workflows of GitHub.
set -eu

app=aigent-claude

case ${1:-} in
    git)
        # The number is that of the user aigent-claude[bot], GitHub knows the author by it.
        number=$(gh api "users/$app%5Bbot%5D" --jq .id)
        GIT_AUTHOR_NAME="${app}[bot]"
        GIT_AUTHOR_EMAIL="$number+${app}[bot]@users.noreply.github.com"
        GIT_COMMITTER_NAME=$GIT_AUTHOR_NAME
        GIT_COMMITTER_EMAIL=$GIT_AUTHOR_EMAIL
        export GIT_AUTHOR_NAME GIT_AUTHOR_EMAIL GIT_COMMITTER_NAME GIT_COMMITTER_EMAIL
        ;;
    gh)
        folder=$(mktemp -d)
        trap 'rm -rf "$folder"' EXIT
        security find-generic-password -s "$app" -w | base64 --decode >"$folder/key.pem"
        id=$(gh api "apps/$app" --jq .id)
        installation=$(gh token installations --key "$folder/key.pem" --app-id "$id" | jq '.[0].id')
        GH_TOKEN=$(gh token generate --key "$folder/key.pem" --app-id "$id" --installation-id "$installation" | jq -r .token)
        rm -rf "$folder"
        export GH_TOKEN
        ;;
    *)
        echo "as-claude: only for gh and git" >&2
        exit 1
        ;;
esac
"$@"
