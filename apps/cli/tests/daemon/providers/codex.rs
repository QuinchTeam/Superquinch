//! Build synthetic App Server replies without interpolating paths in the shell.
use super::*;
use std::path::Path;

fn frames(home: &Path, file: &str, values: &[Value]) {
    let mut lines = String::new();
    for frame in values {
        lines.push_str(&frame.to_string());
        lines.push('\n');
    }
    fs::write(home.join(file), lines).unwrap();
}

pub(crate) fn replies(home: &Path, cwd: &Path, marker: &str) {
    let thread = json!({"id":"same-thread","cwd":cwd,"ephemeral":false,"status":{"type":"idle"}});
    frames(
        home,
        "inspect",
        &[json!({"id":2,"result":{"thread":thread}})],
    );
    for (op, id) in [("start", 2), ("resume", 3)] {
        frames(
            home,
            op,
            &[json!({"id":id,"result":{
                "thread":thread,"cwd":cwd,"approvalPolicy":"on-request","approvalsReviewer":"user",
                "sandbox":{"type":"readOnly","networkAccess":false}
            }})],
        );
        frames(
            home,
            &format!("answer-{op}"),
            &[
                json!({"id":4,"result":{"turn":{"id":"t","status":"inProgress"}}}),
                json!({"method":"item/started","params":{"threadId":"same-thread","turnId":"t",
                "item":{"id":"msg","type":"agentMessage","text":""}}}),
                json!({"method":"item/completed","params":{"threadId":"same-thread","turnId":"t",
                "item":{"id":"msg","type":"agentMessage","phase":"final_answer","text":format!("{marker}-{op}")}}}),
                json!({"method":"turn/completed","params":{"threadId":"same-thread","turn":{"id":"t","status":"completed"}}}),
            ],
        );
    }
}
