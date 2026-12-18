use super::Result;

pub struct Change<K> {
    pub key: K,
    pub from: String,
    pub to: String,
}

/// Independent readback verifies both the transaction and any recovery.
pub fn apply<K: Copy>(
    changes: &[Change<K>],
    mut read: impl FnMut(K) -> Result<String>,
    mut write: impl FnMut(K, &str) -> Result<()>,
    mut label: impl FnMut(K) -> String,
) -> Result<()> {
    let mut touched = 0;
    let outcome: Result<()> = (|| {
        for change in changes {
            // Avoid overwriting another actor's change since the preview.
            if read(change.key)? != change.from {
                return Err(format!("Route modifiée entre-temps : {}", label(change.key)).into());
            }
            touched += 1; // A failing device call may already have changed the route.
            write(change.key, &change.to)?;
            if read(change.key)? != change.to {
                return Err(format!("Changement non confirmé : {}", label(change.key)).into());
            }
        }
        for change in changes {
            if read(change.key)? != change.to {
                return Err(format!("Vérification finale : {}", label(change.key)).into());
            }
        }
        Ok(())
    })();
    let Err(cause) = outcome else { return Ok(()) };
    for change in changes[..touched].iter().rev() {
        if read(change.key).is_ok_and(|current| current == change.from) {
            continue;
        }
        let _ = write(change.key, &change.from);
    }
    let not_verified: Vec<_> = changes[..touched]
        .iter()
        .filter(|c| !read(c.key).is_ok_and(|current| current == c.from))
        .map(|c| label(c.key))
        .collect();
    let restore = if not_verified.is_empty() {
        "Aucune route à restaurer ou restauration confirmée".to_owned()
    } else {
        format!("Restauration non confirmée : {}", not_verified.join(", "))
    };
    Err(format!("{cause}. {restore}.").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn every_failed_role_is_restored_even_if_the_write_partially_applied() {
        let changes = (0..6)
            .map(|key| Change {
                key,
                from: format!("old{key}"),
                to: "new".into(),
            })
            .collect::<Vec<_>>();
        for fail in 0..6 {
            let routes = RefCell::new(changes.iter().map(|c| c.from.clone()).collect::<Vec<_>>());
            let error = apply(
                &changes,
                |k| Ok(routes.borrow()[k].clone()),
                |k, value| {
                    routes.borrow_mut()[k] = value.into();
                    if k == fail && value == "new" {
                        Err("injected".into())
                    } else {
                        Ok(())
                    }
                },
                |k| k.to_string(),
            )
            .unwrap_err()
            .to_string();
            assert!(error.contains("restauration confirmée"));
            assert!(changes.iter().all(|c| routes.borrow()[c.key] == c.from));
        }
    }

    #[test]
    fn failed_restore_is_named_instead_of_implying_success() {
        let routes = RefCell::new(vec!["old".to_owned()]);
        let error = apply(
            &[Change {
                key: 0,
                from: "old".into(),
                to: "new".into(),
            }],
            |k| Ok(routes.borrow()[k].clone()),
            |k, v| {
                if v == "new" {
                    routes.borrow_mut()[k] = v.into();
                    Err("apply".into())
                } else {
                    Err("restore".into())
                }
            },
            |_| "sortie / multimédia".into(),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("Restauration non confirmée : sortie / multimédia"));
    }

    #[test]
    fn changed_baseline_is_never_overwritten() {
        let error = apply(
            &[Change {
                key: 0,
                from: "old".into(),
                to: "new".into(),
            }],
            |_| Ok("external".into()),
            |_, _| panic!("must not write"),
            |_| "prise".into(),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("entre-temps"));
    }
}
