use super::*;

fn method(init: &Value) -> Result<(), Fault> {
    let mut personal = init["authMethods"]
        .as_array()
        .ok_or_else(failed)?
        .iter()
        .filter(|method| method["id"] == "oauth-personal");
    let Some(method) = personal.next() else {
        return Err(unsupported());
    };
    if personal.next().is_some() || method.get("type").is_some_and(|kind| kind != "agent") {
        return Err(unsupported());
    }
    Ok(())
}

fn unsupported() -> Fault {
    Fault::new(
        -32012,
        "Antigravity did not offer its Google browser sign-in. Check the approved installation and profile",
    )
}

impl Channel {
    pub(super) async fn antigravity(
        &mut self,
        cwd: &str,
        prompt: impl FnOnce(LoginPrompt),
    ) -> Result<(), Fault> {
        let init = self.acp_reply(1, false).await?;
        if init["protocolVersion"] != 1 || !init["agentCapabilities"].is_object() {
            return Err(failed());
        }
        let caps = &init["agentCapabilities"];
        let status = caps["auth"]["status"].is_object();
        if status {
            if self.known_account(2).await? {
                return Ok(());
            }
        } else if caps["sessionCapabilities"]["list"].is_object() {
            // The pin does not always advertise auth/status. Only an explicit
            // auth-required error on a read-only request can start login.
            self.acp_send(2, "session/list", json!({"cwd":cwd})).await?;
            let list = self.acp_reply(2, true).await?;
            if !list.is_null() {
                return Err(Fault::new(
                    -32012,
                    "Antigravity did not request sign-in. Check the existing account before continuing",
                ));
            }
        } else {
            return Err(unsupported());
        }
        method(&init)?;
        self.acp_send(3, "authenticate", json!({"methodId":"oauth-personal"}))
            .await?;
        prompt(LoginPrompt {
            url: None,
            code: None,
        });
        let result = self.acp_reply(3, false).await?;
        if result
            .as_object()
            .is_none_or(|v| v.keys().any(|key| key != "_meta"))
            || (status && !self.known_account(4).await?)
        {
            return Err(failed());
        }
        Ok(())
    }

    async fn known_account(&mut self, id: u64) -> Result<bool, Fault> {
        self.acp_send(id, "auth/status", json!({})).await?;
        match self.acp_reply(id, false).await?["state"].as_str() {
            Some("authenticated") => Ok(true),
            Some("unauthenticated") => Ok(false),
            _ => Err(failed()),
        }
    }

    async fn acp_send(&mut self, id: u64, method: &str, params: Value) -> Result<(), Fault> {
        self.send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await
    }

    async fn acp_reply(&mut self, id: u64, allow_required: bool) -> Result<Value, Fault> {
        loop {
            let mut frame = self.receive().await?;
            if frame["jsonrpc"] != "2.0" {
                return Err(failed());
            }
            if frame["method"] == "auth/status_update" {
                continue;
            }
            if frame["id"] != id || frame.get("method").is_some() {
                return Err(failed());
            }
            if let Some(error) = frame.get("error") {
                if allow_required && error["code"] == -32000 && frame.get("result").is_none() {
                    return Ok(Value::Null);
                }
                return Err(failed());
            }
            if !frame["result"].is_object() {
                return Err(failed());
            }
            return Ok(frame["result"].take());
        }
    }
}
