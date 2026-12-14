use super::*;
use crate::{
    identifier, plain,
    sdk::{records::*, Manifest},
    INVALID,
};
use std::collections::HashSet;

fn field_name(name: &str) -> bool {
    identifier(name) && !name.contains('.')
}

fn fields_valid(fields: &[Field], nested: bool) -> bool {
    let mut names = HashSet::new();
    (1..=64).contains(&fields.len())
        && fields.iter().all(|f| {
            field_name(&f.name)
                && names.insert(&f.name)
                && match &f.kind {
                    Kind::Decimal { scale } => *scale <= 18,
                    Kind::Rows { fields } => !nested && fields_valid(fields, true),
                    _ => true,
                }
        })
}

pub(super) fn schema_valid(schema: &Schema) -> bool {
    let mut types = HashSet::new();
    let mut reads = HashSet::new();
    let id = |t: &RecordType, name: &str| {
        t.fields
            .iter()
            .any(|f| f.name == name && f.kind == Kind::Id)
    };
    schema.version > 0
        && (1..=64).contains(&schema.types.len())
        && schema.reads.len() <= 64
        && schema.types.iter().all(|t| {
            let mut unique = HashSet::new();
            field_name(&t.action)
                && types.insert(&t.action)
                && fields_valid(&t.fields, false)
                && id(t, "key")
                && t.unique.iter().all(|k| unique.insert(k) && id(t, k))
                && t.parent.as_ref().is_none_or(|name| {
                    schema
                        .types
                        .iter()
                        .any(|p| p.action == *name && p.parent.is_none())
                })
        })
        && schema.reads.iter().all(|p| {
            let mut seen = HashSet::new();
            identifier(&p.action)
                && reads.insert(&p.action)
                && (1..=256).contains(&p.fields.len())
                && p.fields.iter().all(|s| {
                    seen.insert(s)
                        && s.split_once('.').is_some_and(|(ty, name)| {
                            schema
                                .types
                                .iter()
                                .any(|t| t.action == ty && t.fields.iter().any(|f| f.name == name))
                        })
                })
        })
}

pub(crate) fn validate_manifest(m: &Manifest) -> Result<()> {
    let Some(s) = &m.records else { return Ok(()) };
    let journal = |name: &str| {
        m.actions
            .iter()
            .find(|a| a.name == name && a.input == Scope::Journal)
    };
    if !schema_valid(s)
        || s.types
            .iter()
            .any(|t| !journal(&t.action).is_some_and(|a| a.outputs.contains(&Output::Append)))
        || s.reads.iter().any(|p| journal(&p.action).is_none())
    {
        return Err(INVALID);
    }
    for a in m.actions.iter().filter(|a| a.input == Scope::Journal) {
        let append = a.outputs.contains(&Output::Append);
        if a.name == "probe"
            && (append
                || s.read("probe")
                    .is_none_or(|p| !p.all || p.fields.iter().any(|f| !f.ends_with(".key"))))
        {
            return Err(INVALID);
        }
        if a.outputs
            .iter()
            .any(|o| !matches!(o, Output::Tables | Output::Append))
            || append != s.types.iter().any(|t| t.action == a.name)
            || s.read(&a.name).map_or(!append, |p| append && p.all)
        {
            return Err(INVALID);
        }
    }
    Ok(())
}

fn matches_fields(data: &Value, fields: &[Field]) -> bool {
    let Some(map) = data.as_object() else {
        return false;
    };
    map.len() == fields.len()
        && fields.iter().all(|f| {
            let Some(v) = map.get(&f.name) else {
                return false;
            };
            match &f.kind {
                Kind::Id => v.as_str().is_some_and(identifier),
                Kind::Text => v
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty() && plain(s, 1024)),
                Kind::Date => v
                    .as_str()
                    .is_some_and(|s| kassiber_commerce::date(s).is_ok()),
                Kind::Flag => v.is_boolean(),
                Kind::Count => v.as_u64().is_some_and(|n| u32::try_from(n).is_ok()),
                Kind::Msat => v
                    .as_str()
                    .is_some_and(|s| sdk::units(s, 0).as_deref() == Ok(s)),
                Kind::Decimal { scale } => v
                    .as_str()
                    .is_some_and(|s| s.len() <= 84 && sdk::units(s, *scale).is_ok()),
                Kind::Rows { fields } => v.as_array().is_some_and(|rows| {
                    rows.len() <= 128 && rows.iter().all(|r| matches_fields(r, fields))
                }),
            }
        })
}

pub(super) fn check(schema: &Schema, records: &[Record]) -> Result<()> {
    if records.len() > MAX_SLOTS {
        return Err(LIMIT);
    }
    if !schema_valid(schema) {
        return Err(BAD);
    }
    let mut roots = HashMap::new();
    let mut unique = HashSet::new();
    for r in records {
        let t = schema
            .types
            .iter()
            .find(|t| t.action == r.action)
            .ok_or(BAD)?;
        if !matches_fields(&r.data, &t.fields) || !pin(&r.author) {
            return Err(BAD);
        }
        let key = r.key()?;
        if let Some(parent) = &t.parent {
            if roots.get(key) != Some(&parent) {
                return Err(BAD);
            }
        } else if roots.insert(key, &t.action).is_some() {
            return Err(BAD);
        }
        for name in &t.unique {
            if !unique.insert((&t.action, name, r.data[name].as_str().ok_or(BAD)?)) {
                return Err(BAD);
            }
        }
    }
    Ok(())
}

// Reject duplicate object fields at every level before a Value parser can
// discard a spelling. Restrict command nesting before allocating subtrees.
pub(super) fn parse(bytes: &[u8]) -> Result<Value> {
    use serde::de::{DeserializeSeed, Error, MapAccess, SeqAccess, Visitor};
    struct Strict(u8);
    impl<'de> DeserializeSeed<'de> for Strict {
        type Value = Value;
        fn deserialize<D: serde::Deserializer<'de>>(
            self,
            d: D,
        ) -> std::result::Result<Value, D::Error> {
            if self.0 > 4 {
                return Err(D::Error::custom(BAD));
            }
            d.deserialize_any(self)
        }
    }
    impl<'de> Visitor<'de> for Strict {
        type Value = Value;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("typed record")
        }
        fn visit_str<E: Error>(self, s: &str) -> std::result::Result<Value, E> {
            Ok(s.into())
        }
        fn visit_bool<E: Error>(self, b: bool) -> std::result::Result<Value, E> {
            Ok(b.into())
        }
        fn visit_u64<E: Error>(self, n: u64) -> std::result::Result<Value, E> {
            Ok(n.into())
        }
        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> std::result::Result<Value, M::Error> {
            let mut out = serde_json::Map::new();
            while let Some(k) = map.next_key::<String>()? {
                if !field_name(&k) || out.len() >= 64 || out.contains_key(&k) {
                    return Err(M::Error::custom(BAD));
                }
                out.insert(k, map.next_value_seed(Strict(self.0 + 1))?);
            }
            Ok(Value::Object(out))
        }
        fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> std::result::Result<Value, S::Error> {
            let mut out = vec![];
            while let Some(v) = seq.next_element_seed(Strict(self.0 + 1))? {
                if out.len() >= 128 {
                    return Err(S::Error::custom(BAD));
                }
                out.push(v);
            }
            Ok(Value::Array(out))
        }
    }
    let mut d = serde_json::Deserializer::from_slice(bytes);
    let value = Strict(0).deserialize(&mut d).map_err(|_| BAD)?;
    d.end().map_err(|_| BAD)?;
    Ok(value)
}
