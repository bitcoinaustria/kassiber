use kassiber_extension_sdk::*;

extension!("../extension.json", handle);

pub fn handle(_request: Request) -> Reply {
    // Replace this stub and declare only the inputs your handler needs.
    Err(Failure::Unsupported)
}

#[test]
fn unimplemented_actions_are_rejected() {
    assert!(matches!(
        handle(Request {
            api: API,
            action: "unknown".into(),
            input: Input::None,
        }),
        Err(Failure::Unsupported)
    ));
}
