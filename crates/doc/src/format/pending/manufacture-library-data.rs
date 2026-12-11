//! A manufacturing job saves more of what its interface sets: a library tool's cutting data
//! (`cutting`: spindle speed, feeds, stepdown and stepover that new operations start from), an
//! operation's `suppressed` and `locked` flags, and the machine a setup runs on (`machine`, a
//! built-in machine's name). Each is left out of the file when unset, so older designs need no
//! transformation and read as before (no library data, nothing suppressed or locked, the
//! default machine). The last release warns about the newer format number and opens the
//! design without the job, which it keeps for its next save.
