//! A small bencode writer. Dictionaries are emitted with keys sorted by raw bytes.

use std::collections::BTreeMap;

#[derive(Clone)]
pub enum Value {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Dict(BTreeMap<Vec<u8>, Value>),
}

impl Value {
    pub fn str(s: &str) -> Self {
        Value::Bytes(s.as_bytes().to_vec())
    }

    pub fn dict(pairs: Vec<(&str, Value)>) -> Self {
        let mut m = BTreeMap::new();
        for (k, v) in pairs {
            m.insert(k.as_bytes().to_vec(), v);
        }
        Value::Dict(m)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut o = Vec::new();
        self.write(&mut o);
        o
    }

    fn write(&self, o: &mut Vec<u8>) {
        match self {
            Value::Int(n) => {
                o.push(b'i');
                o.extend(n.to_string().into_bytes());
                o.push(b'e');
            }
            Value::Bytes(b) => {
                o.extend(b.len().to_string().into_bytes());
                o.push(b':');
                o.extend(b);
            }
            Value::List(xs) => {
                o.push(b'l');
                for x in xs {
                    x.write(o);
                }
                o.push(b'e');
            }
            Value::Dict(m) => {
                o.push(b'd');
                for (k, v) in m {
                    o.extend(k.len().to_string().into_bytes());
                    o.push(b':');
                    o.extend(k);
                    v.write(o);
                }
                o.push(b'e');
            }
        }
    }
}
