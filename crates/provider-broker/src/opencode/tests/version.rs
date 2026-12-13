//! `opencode-version.test.ts`: the version switch.

use super::*;

fn argvs(fake: &Fake) -> Vec<Vec<String>> {
    fake.runs().into_iter().map(|run| run.argv).collect()
}

#[test]
fn refuses_unaudited_channel_builds_before_starting_a_server() {
    for version in ["opencode v2.2.0-beta.1", "opencode v2.2.0+custom"] {
        let fake = Fake::new(version);
        let status = status(&fake.host(), &fake.turn());
        assert_eq!(status.state, ProviderState::Error, "{version}");
        assert!(status.message.contains("stable OpenCode 2"), "{version}");
        assert_eq!(argvs(&fake), [["--version"]]);
    }
}

#[test]
fn reports_an_unknown_future_major_before_config_discovery_or_chat_starts() {
    let fake = Fake::new("opencode v3.0.0");
    let status = status(&fake.host(), &fake.turn());
    assert_eq!(status.state, ProviderState::Error);
    assert_eq!(
        status.message,
        "This OpenCode major version is not supported by this build."
    );
    assert!(status.models.is_empty());
    let request = chat_request("provider/model", json!({}));
    let (result, _, _) = run_chat(&fake, &fake.host(), &request, None);
    assert_eq!(
        result.unwrap_err().message(),
        "This OpenCode major version is not supported by this build."
    );
    assert_eq!(argvs(&fake), [["--version"], ["--version"]]);
}

#[test]
fn the_version_check_discards_the_cli_log_on_posix() {
    let fake = Fake::new("1.18.10");
    let cwd = fake.turn();
    check_version(&fake.host(), &fake.executable(), &cwd).unwrap();
    let logs = cwd.join("version/opencode-runtime/data/opencode/log");
    for name in ["opencode.log", "opencode-latest.log"] {
        assert_eq!(
            std::fs::read_link(logs.join(name)).unwrap(),
            Path::new("/dev/null")
        );
    }
    let run = &fake.runs()[0];
    assert_eq!(
        run.vars.get("XDG_DATA_HOME").map(PathBuf::from),
        Some(cwd.join("version/opencode-runtime/data"))
    );
}
