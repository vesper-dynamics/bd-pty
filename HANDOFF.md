# bd-pty · handoff

Updated 2027-01-02.

## True now

- Starts shells or literal commands on a PTY, resizes them, reports exit status
  and names the foreground group.
- Ending a session signals only its own process group; a background thread reaps it.
- Used by bd-terminal-view and Ember.

## Broken or untested

- Tested on Linux only.

## Next

- Nothing planned. Change it when a consumer needs to.
