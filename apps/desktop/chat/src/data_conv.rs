//! Conversions between Moonframe [`Data`] values and [`serde_json::Value`].

use {
    moonframe::Data,
    serde_json::{Map, Number, Value},
    std::collections::BTreeMap,
};

/// Convert a Moonframe [`Data`] value into [`serde_json::Value`].
#[must_use]
pub fn data_to_json(data: &Data) -> Value {
    match data {
        Data::Nil => Value::Null,
        Data::Bool(b) => Value::Bool(*b),
        Data::Integer(i) => Value::Number((*i).into()),
        Data::Number(f) => Number::from_f64(*f).map_or(Value::Null, Value::Number),
        Data::String(s) => Value::String(s.clone()),
        Data::List(items) => Value::Array(items.iter().map(data_to_json).collect()),
        Data::Map(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.clone(), data_to_json(v));
            }
            Value::Object(out)
        },
        Data::VirtualList(list) => {
            let len = list.len();
            let mut items = Vec::with_capacity(len);
            for idx in 0..len {
                if let Some(item) = list.get(idx) {
                    items.push(data_to_json(&item));
                }
            }
            Value::Array(items)
        },
    }
}

/// Convert a [`serde_json::Value`] into a Moonframe [`Data`] value.
#[must_use]
pub fn json_to_data(value: &Value) -> Data {
    match value {
        Value::Null => Data::Nil,
        Value::Bool(b) => Data::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Data::Integer(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_or_else(|_| Data::Number(u as f64), Data::Integer)
            } else if let Some(f) = n.as_f64() {
                Data::Number(f)
            } else {
                Data::Nil
            }
        },
        Value::String(s) => Data::String(s.clone()),
        Value::Array(items) => Data::List(items.iter().map(json_to_data).collect()),
        Value::Object(map) => {
            let mut out = BTreeMap::new();
            for (k, v) in map {
                out.insert(k.clone(), json_to_data(v));
            }
            Data::Map(out)
        },
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use {
        crate::data_conv::{data_to_json, json_to_data},
        serde_json::json,
    };

    #[test]
    fn round_trips_nested_json() {
        let original = json!({
            "name": "moltis",
            "count": 42,
            "ratio": 0.5,
            "enabled": true,
            "empty": null,
            "items": [1, "two", {"nested": false}],
        });
        let data = json_to_data(&original);
        assert_eq!(data_to_json(&data), original);
    }
}
