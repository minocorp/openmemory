pub(crate) fn connect_script(_origin: &str, _code: &str) -> String {
    "#!/bin/sh\necho 'this build cannot connect another machine yet' >&2\nexit 1\n".to_owned()
}
