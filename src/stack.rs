//! Widgets that share one place on the dock. The pins stay a plain list, so
//! taking one away leaves the others; a stack only names which of them share.

/// The pins grouped by the place they stand in, in the order of the dock. A
/// place is where the first of its pins is.
pub fn groups(keys: &[String], stacks: &[Vec<String>]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut placed = vec![None; stacks.len()];
    for (index, key) in keys.iter().enumerate() {
        match stacks.iter().position(|stack| stack.contains(key)) {
            Some(stack) => match placed[stack] {
                Some(group) => {
                    let group: &mut Vec<usize> = &mut groups[group];
                    group.push(index);
                }
                None => {
                    placed[stack] = Some(groups.len());
                    groups.push(vec![index]);
                }
            },
            None => groups.push(vec![index]),
        }
    }
    groups
}

/// Forgets pins that have left the dock, and stacks with nothing left to share.
pub fn prune(stacks: &mut Vec<Vec<String>>, keys: &[String]) {
    for stack in stacks.iter_mut() {
        stack.retain(|key| keys.contains(key));
    }
    stacks.retain(|stack| stack.len() > 1);
}

/// Puts two pins, and whatever shares a place with either, into one.
pub fn join(stacks: &mut Vec<Vec<String>>, first: &str, second: &str) {
    let mut joined = Vec::new();
    for key in [first, second] {
        let held = stacks
            .iter()
            .position(|stack| stack.iter().any(|held| held == key))
            .map_or_else(|| vec![key.to_owned()], |at| stacks.remove(at));
        for held in held {
            if !joined.contains(&held) {
                joined.push(held);
            }
        }
    }
    if joined.len() > 1 {
        stacks.push(joined);
    }
}

pub fn leave(stacks: &mut Vec<Vec<String>>, key: &str) {
    for stack in stacks.iter_mut() {
        stack.retain(|held| held != key);
    }
    stacks.retain(|stack| stack.len() > 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(names: &str) -> Vec<String> {
        names.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn a_dropped_pin_joins_the_place_it_was_dropped_on() {
        let mut settings = crate::settings::Settings::default();
        let pins: Vec<String> = settings.pins.iter().map(crate::apps::App::key).collect();
        // The first is dropped on the third, and lands where the third stands.
        settings.stack_onto(&pins[..1], &pins[2]);
        settings.arrange_stacks();
        assert_eq!(settings.pin_groups()[1], [1, 2]);
        assert_eq!(settings.pins[1].key(), pins[2]);
        assert_eq!(settings.pins[2].key(), pins[0]);
    }

    #[test]
    fn a_stack_takes_one_place_and_outlives_one_removal() {
        let mut stacks = Vec::new();
        join(&mut stacks, "b", "c");
        join(&mut stacks, "c", "d");
        assert_eq!(
            groups(&keys("a b c d e"), &stacks),
            [vec![0], vec![1, 2, 3], vec![4]]
        );
        prune(&mut stacks, &keys("a c d e"));
        assert_eq!(groups(&keys("a c d e"), &stacks).len(), 3);
        leave(&mut stacks, "c");
        assert!(stacks.is_empty());
    }
}
