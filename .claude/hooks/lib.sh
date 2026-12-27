# Shared by the hooks. They get one line of JSON on standard input. It is read without
# jq or Python, because neither is on every machine that can build Residue.

# The text of one string field, such as `command`. Empty when it isn't there.
field() {
  printf '%s' "$1" | tr '\n' ' ' |
    grep -oE "\"$2\"[[:space:]]*:[[:space:]]*\"([^\"\\\\]|\\\\.)*\"" | head -n 1 |
    sed -E "s/^\"$2\"[[:space:]]*:[[:space:]]*\"//; s/\"\$//" |
    awk '{
      out = ""
      for (i = 1; i <= length($0); i++) {
        c = substr($0, i, 1)
        if (c != "\\") { out = out c; continue }
        i++
        c = substr($0, i, 1)
        if (c == "n") out = out "\n"
        else if (c == "t") out = out "\t"
        else out = out c
      }
      print out
    }'
}

# Answers for a call that is about to be made: `ask` the person, or `deny` it.
answer() {
  printf '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"%s","permissionDecisionReason":"%s"}}\n' "$1" "$2"
  exit 0
}
