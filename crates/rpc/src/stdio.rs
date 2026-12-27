use std::io::{self, BufRead, Write};

use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{RpcError, RpcMessage, RpcObject};

pub fn write_msg<W, Req, Notif, Resp>(
    out: &mut W,
    msg: RpcMessage<Req, Notif, Resp>,
) -> io::Result<()>
where
    W: Write,
    Req: Serialize,
    Notif: Serialize,
    Resp: Serialize,
{
    let value = match msg {
        RpcMessage::Request(id, req) => {
            let mut msg = serde_json::to_value(&req)?;
            msg.as_object_mut()
                .ok_or(io::ErrorKind::NotFound)?
                .insert("id".into(), id.into());
            msg
        }
        RpcMessage::Response(id, resp) => {
            json!({
                "id": id,
                "result": resp,
            })
        }
        RpcMessage::Notification(n) => serde_json::to_value(n)?,
        RpcMessage::Error(id, err) => {
            json!({
                "id": id,
                "error": err,
            })
        }
    };
    let msg = format!("{}\n", serde_json::to_string(&value)?);
    out.write_all(msg.as_bytes())?;
    out.flush()?;
    Ok(())
}

pub fn read_msg<R, Req, Notif, Resp>(
    inp: &mut R,
) -> io::Result<Option<RpcMessage<Req, Notif, Resp>>>
where
    R: BufRead,
    Req: DeserializeOwned,
    Notif: DeserializeOwned,
    Resp: DeserializeOwned,
{
    let mut buf = String::new();
    if inp.read_line(&mut buf)? == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let value: Value = serde_json::from_str(&buf)?;

    match parse_value(value) {
        Ok(msg) => Ok(Some(msg)),
        Err(e) => {
            tracing::error!("receive rpc from stdio error: {e:#}");
            Ok(None)
        }
    }
}

fn parse_value<Req, Notif, Resp>(
    value: Value,
) -> io::Result<RpcMessage<Req, Notif, Resp>>
where
    Req: DeserializeOwned,
    Notif: DeserializeOwned,
    Resp: DeserializeOwned,
{
    let object = RpcObject(value);
    let is_response = object.is_response();
    let msg = if is_response {
        let id = object.get_id().ok_or(io::ErrorKind::NotFound)?;
        let resp = object
            .into_response()
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        match resp {
            Ok(value) => {
                let resp: Resp = serde_json::from_value(value)?;
                RpcMessage::Response(id, resp)
            }
            Err(value) => {
                let err: RpcError = serde_json::from_value(value)?;
                RpcMessage::Error(id, err)
            }
        }
    } else {
        match object.get_id() {
            Some(id) => {
                let req: Req = serde_json::from_value(object.0)?;
                RpcMessage::Request(id, req)
            }
            None => {
                let notif: Notif = serde_json::from_value(object.0)?;
                RpcMessage::Notification(notif)
            }
        }
    };
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use std::io::{self, BufReader};

    use serde_json::Value;

    use super::read_msg;
    use crate::RpcMessage;

    type Message = RpcMessage<Value, Value, Value>;

    fn read(input: &str) -> io::Result<Option<Message>> {
        read_msg(&mut BufReader::new(input.as_bytes()))
    }

    /// The end of the input is told apart from a message that is wrong, for the one who reads
    /// to log it as what it is.
    #[test]
    fn the_end_of_the_input_is_an_error_of_its_own_kind() {
        let ended = read("").unwrap_err();
        assert_eq!(ended.kind(), io::ErrorKind::UnexpectedEof, "{ended:?}");

        let wrong = read("not json\n").unwrap_err();
        assert_ne!(wrong.kind(), io::ErrorKind::UnexpectedEof, "{wrong:?}");
    }

    #[test]
    fn a_message_is_read_up_to_its_line_break() {
        let read = read("{\"id\":1,\"result\":{\"a\":2}}\nrest").unwrap();
        let Some(RpcMessage::Response(1, value)) = read else {
            panic!("a response");
        };
        assert_eq!(value["a"], 2);
    }

    /// Why a response is refused is in the error, and not only that it is.
    #[test]
    fn a_response_that_is_refused_says_why() {
        let both = serde_json::json!({ "id": 1, "result": 1, "error": 2 });
        let refused = super::parse_value::<Value, Value, Value>(both).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
        let why = refused.to_string();
        assert!(why.contains("exactly one"), "{why}");
    }
}
