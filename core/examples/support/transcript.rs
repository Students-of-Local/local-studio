use anyhow::{ensure, Context};
use local_studio_core::{Item, ItemKind, TranscriptOp};

pub(crate) fn answered(item: &Item) -> bool {
    matches!(item.kind, ItemKind::Assistant { streaming: false, .. })
        && item.kind.answer_texts().any(|text| !text.trim().is_empty())
}

pub(crate) fn fold(items: &mut Vec<Item>, op: TranscriptOp) -> anyhow::Result<()> {
    let count = items.len();
    match op {
        TranscriptOp::Reset { items: fresh } => *items = fresh,
        TranscriptOp::Insert { index, item } => {
            let index = usize::try_from(index)?;
            ensure!(index <= count, "insert at {index} past {count} items");
            items.insert(index, item);
        }
        TranscriptOp::Update { index, item } => {
            let index = usize::try_from(index)?;
            let slot = items.get_mut(index).with_context(|| format!("update at {index} past {count} items"))?;
            ensure!(slot.id == item.id, "update at {index} changed item id {} to {}", slot.id, item.id);
            *slot = item;
        }
    }
    Ok(())
}
