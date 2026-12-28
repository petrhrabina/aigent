//! What a request is: its name, its parameters and its result.

use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// The parameters of a request, which know its name and what it is answered with.
pub trait Method: Serialize + DeserializeOwned {
    /// The method of JSON-RPC.
    const NAME: &'static str;
    /// The result.
    type Result: Serialize + DeserializeOwned;
}

/// Says for each type of parameters what method it is and what the result is.
macro_rules! methods {
    ($($name:literal: $params:ty => $result:ty,)+) => {
        $(impl $crate::Method for $params {
            const NAME: &'static str = $name;
            type Result = $result;
        })+
    };
}
pub(crate) use methods;

/// The result of a request that has nothing to say.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Done {}
