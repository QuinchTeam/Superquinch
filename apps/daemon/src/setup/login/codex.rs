use super::*;

const DEVICE: &str = "https://auth.openai.com/codex/device";

fn challenge(result: &Value) -> Result<LoginPrompt, Fault> {
    let code = result["userCode"].as_str().ok_or_else(failed)?;
    if result["verificationUrl"] != DEVICE
        || !matches!(code.len(), 8 | 9)
        || !code.bytes().enumerate().all(|(index, b)| {
            if code.len() == 9 && index == 4 {
                b == b'-'
            } else {
                b.is_ascii_uppercase() || b.is_ascii_digit()
            }
        })
    {
        return Err(failed());
    }
    Ok(LoginPrompt {
        url: Some(DEVICE.into()),
        code: Some(code.into()),
    })
}

impl Channel {
    pub(super) async fn codex(&mut self, prompt: impl FnOnce(LoginPrompt)) -> Result<(), Fault> {
        let init = self.codex_reply(1).await?;
        if init["userAgent"]
            .as_str()
            .is_none_or(|s| s.trim().is_empty())
        {
            return Err(failed());
        }
        self.send(&json!({"method":"initialized","params":{}}))
            .await?;
        if self.account(2).await? {
            return Ok(());
        }
        self.send(&json!({"id":3,"method":"account/login/start",
            "params":{"type":"chatgptDeviceCode"}}))
            .await?;
        let started = self.codex_reply(3).await.map_err(|_| Fault::new(
            -32012, "Codex could not start device sign-in. Check that your account or workspace permits device codes"
        ))?;
        if started["type"] != "chatgptDeviceCode" {
            return Err(failed());
        }
        let id = started["loginId"]
            .as_str()
            .filter(|s| superquinch_harness::valid_id(s))
            .ok_or_else(failed)?;
        self.pending = Some(id.to_owned());
        prompt(challenge(&started)?);
        let notification = self.codex_event().await?;
        let result = &notification["params"];
        if notification["method"] != "account/login/completed" || result["loginId"] != id {
            return Err(failed());
        }
        self.pending = None;
        if result["success"] != true || !result["error"].is_null() || !self.account(4).await? {
            return Err(failed());
        }
        Ok(())
    }

    async fn account(&mut self, id: u64) -> Result<bool, Fault> {
        self.send(&json!({"id":id,"method":"account/read","params":{"refreshToken":false}}))
            .await?;
        let account = self.codex_reply(id).await?;
        if account["requiresOpenaiAuth"] != true {
            return Err(failed());
        }
        match account.get("account") {
            Some(Value::Null) => Ok(false),
            Some(value) if value["type"] == "chatgpt" => Ok(true),
            _ => Err(Fault::new(
                -32012,
                "Codex reported a different or unsupported identity. Keep the original account for this profile",
            )),
        }
    }

    async fn codex_reply(&mut self, id: u64) -> Result<Value, Fault> {
        let mut frame = self.codex_event().await?;
        if frame["id"] != id
            || frame.get("method").is_some()
            || frame.get("error").is_some()
            || !frame["result"].is_object()
        {
            return Err(failed());
        }
        Ok(frame["result"].take())
    }

    async fn codex_event(&mut self) -> Result<Value, Fault> {
        loop {
            let frame = self.receive().await?;
            match frame["method"].as_str() {
                Some("account/updated" | "account/rateLimits/updated") => continue,
                _ => return Ok(frame),
            }
        }
    }
}
