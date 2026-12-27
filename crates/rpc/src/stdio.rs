use std::{
    io::{self, BufRead, Write},
    thread,
};

use crossbeam_channel::{Receiver, Sender};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{RpcError, RpcMessage, RpcObject};

pub fn stdio_transport<W, R, Req1, Notif1, Resp1, Req2, Notif2, Resp2>(
    mut writer: W,
    writer_receiver: Receiver<RpcMessage<Req2, Notif2, Resp2>>,
    mut reader: R,
    reader_sender: Sender<RpcMessage<Req1, Notif1, Resp1>>,
) where
    W: 'static + Write + Send,
    R: 'static + BufRead + Send,
    Req1: 'static + Serialize + DeserializeOwned + Send + Sync,
    Notif1: 'static + Serialize + DeserializeOwned + Send + Sync,
    Resp1: 'static + Serialize + DeserializeOwned + Send + Sync,
    Req2: 'static + Serialize + DeserializeOwned + Send + Sync,
    Notif2: 'static + Serialize + DeserializeOwned + Send + Sync,
    Resp2: 'static + Serialize + DeserializeOwned + Send + Sync,
{
    thread::spawn(move || {
        for value in writer_receiver {
            if let Err(err) = write_msg(&mut writer, value) {
                // The other side is gone, or the message could not be serialized.
                tracing::warn!(
                    "writing an rpc message failed, nothing more is written: {err:#}"
                );
                return;
            };
        }
    });
    thread::spawn(move || {
        loop {
            match read_msg(&mut reader) {
                Ok(Some(msg)) => {
                    if let Err(err) = reader_sender.send(msg) {
                        // Whoever took the messages has ended, as at a shutdown.
                        tracing::debug!(
                            "nobody takes the rpc messages any more, reading \
                             ends: {err}"
                        );
                        return;
                    }
                }
                Ok(None) => {}
                // The other side closed its output, as it does when it ends.
                Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => {
                    tracing::info!("the other side of the rpc closed: {err}");
                    return;
                }
                Err(err) => {
                    tracing::warn!(
                        "reading an rpc message failed, nothing more is read: \
                         {err:#}"
                    );
                    return;
                }
            }
        }
    });
}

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
