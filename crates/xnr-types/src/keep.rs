//! Writes the state of a machine as bytes and takes it back in place.
//!
//! What is written has no names and no types. [`Keep::shape`] is another number
//! when a field, its name or its type is another, and whoever stores a state
//! stores that too and compares it.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};

/// The bytes are not those of such a state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Broken;

/// What is left of the bytes of a state.
pub struct Source<'a>(pub &'a [u8]);

impl<'a> Source<'a> {
    pub fn take(&mut self, count: usize) -> Result<&'a [u8], Broken> {
        let (now, later) = self.0.split_at_checked(count).ok_or(Broken)?;
        self.0 = later;
        Ok(now)
    }

    /// A value of its own.
    pub fn read<T: Keep + Default>(&mut self) -> Result<T, Broken> {
        let mut value = T::default();
        value.restore(self)?;
        Ok(value)
    }
}

/// No list of a state is longer.
const MOST: usize = 1 << 26;

pub trait Keep {
    fn store(&self, out: &mut Vec<u8>);
    /// After an error some of it may have changed.
    fn restore(&mut self, from: &mut Source) -> Result<(), Broken>;
    /// A number for what is written, whatever the values are.
    fn shape(&self) -> u64;

    fn store_all(items: &[Self], out: &mut Vec<u8>)
    where
        Self: Sized,
    {
        for item in items {
            item.store(out);
        }
    }

    fn restore_all(items: &mut [Self], from: &mut Source) -> Result<(), Broken>
    where
        Self: Sized,
    {
        items.iter_mut().try_for_each(|item| item.restore(from))
    }
}

macro_rules! numbers {
    ($($number:ty)*) => {$(
        impl Keep for $number {
            fn store(&self, out: &mut Vec<u8>) {
                out.extend(self.to_le_bytes());
            }
            fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
                let bytes = from.take(size_of::<Self>())?;
                *self = Self::from_le_bytes(bytes.try_into().map_err(|_| Broken)?);
                Ok(())
            }
            fn shape(&self) -> u64 {
                sum(&[stringify!($number).as_bytes()])
            }
        }
    )*};
}

numbers!(u16 u32 u64 u128 i32 i64);

/// Zeros that are fewer are written like other bytes.
const FEW: usize = 16;

/// Memory is mostly zeros, so many bytes are written as how many zeros there
/// are, how many others follow, and those.
impl Keep for u8 {
    fn store(&self, out: &mut Vec<u8>) {
        out.push(*self);
    }

    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        *self = from.take(1)?[0];
        Ok(())
    }

    fn shape(&self) -> u64 {
        1
    }

    fn store_all(mut items: &[u8], out: &mut Vec<u8>) {
        while !items.is_empty() {
            let zeros = items.iter().take_while(|byte| **byte == 0).count();
            items = &items[zeros..];
            let mut others = 0;
            while let Some(more) = items[others..].iter().position(|byte| *byte == 0) {
                others += more;
                let run = items[others..].iter().take_while(|byte| **byte == 0);
                let run = run.take(FEW).count();
                if run == FEW || others + run == items.len() {
                    break;
                }
                others += run;
            }
            if !items[others..].starts_with(&[0]) {
                others = items.len();
            }
            (zeros as u32).store(out);
            (others as u32).store(out);
            out.extend(&items[..others]);
            items = &items[others..];
        }
    }

    fn restore_all(mut items: &mut [u8], from: &mut Source) -> Result<(), Broken> {
        while !items.is_empty() {
            let (zeros, others) = (from.read::<u32>()? as usize, from.read::<u32>()? as usize);
            let Some(total) = zeros.checked_add(others) else {
                return Err(Broken);
            };
            if total == 0 || total > items.len() {
                return Err(Broken);
            }
            let (now, later) = items.split_at_mut(total);
            // Memory that nobody has written yet takes no room, and it stays so.
            for page in now[..zeros].chunks_mut(4096) {
                if page.iter().fold(0, |all, byte| all | byte) != 0 {
                    page.fill(0);
                }
            }
            now[zeros..].copy_from_slice(from.take(others)?);
            items = later;
        }
        Ok(())
    }
}

impl Keep for usize {
    fn store(&self, out: &mut Vec<u8>) {
        (*self as u64).store(out);
    }
    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        *self = usize::try_from(from.read::<u64>()?).map_err(|_| Broken)?;
        Ok(())
    }
    fn shape(&self) -> u64 {
        2
    }
}

impl Keep for bool {
    fn store(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }
    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        *self = match from.read::<u8>()? {
            0 => false,
            1 => true,
            _ => return Err(Broken),
        };
        Ok(())
    }
    fn shape(&self) -> u64 {
        3
    }
}

impl<T: Keep, const N: usize> Keep for [T; N] {
    fn store(&self, out: &mut Vec<u8>) {
        T::store_all(self, out);
    }
    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        T::restore_all(self, from)
    }
    fn shape(&self) -> u64 {
        shape_of("array", &[N as u64, self.first().map_or(0, T::shape)])
    }
}

impl<T: Keep + Default> Keep for Vec<T> {
    fn store(&self, out: &mut Vec<u8>) {
        self.len().store(out);
        T::store_all(self, out);
    }
    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        let length = from.read::<usize>()?;
        if length > MOST {
            return Err(Broken);
        }
        self.resize_with(length, T::default);
        T::restore_all(self, from)
    }
    fn shape(&self) -> u64 {
        shape_of("list", &[T::default().shape()])
    }
}

impl<T: Keep + Default + Clone> Keep for VecDeque<T> {
    fn store(&self, out: &mut Vec<u8>) {
        self.iter().cloned().collect::<Vec<T>>().store(out);
    }
    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        *self = from.read::<Vec<T>>()?.into();
        Ok(())
    }
    fn shape(&self) -> u64 {
        Vec::<T>::new().shape()
    }
}

impl<K: Keep + Default + Ord + Clone, V: Keep + Default + Clone> Keep for BTreeMap<K, V> {
    fn store(&self, out: &mut Vec<u8>) {
        let pairs = self.iter().map(|(key, value)| (key.clone(), value.clone()));
        pairs.collect::<Vec<(K, V)>>().store(out);
    }
    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        *self = from.read::<Vec<(K, V)>>()?.into_iter().collect();
        Ok(())
    }
    fn shape(&self) -> u64 {
        Vec::<(K, V)>::new().shape()
    }
}

impl<T: Keep + Default> Keep for Option<T> {
    fn store(&self, out: &mut Vec<u8>) {
        self.is_some().store(out);
        if let Some(value) = self {
            value.store(out);
        }
    }
    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        if from.read()? {
            self.get_or_insert_default().restore(from)
        } else {
            *self = None;
            Ok(())
        }
    }
    fn shape(&self) -> u64 {
        shape_of("option", &[T::default().shape()])
    }
}

impl<T: Keep + Copy> Keep for Cell<T> {
    fn store(&self, out: &mut Vec<u8>) {
        self.get().store(out);
    }
    fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
        self.get_mut().restore(from)
    }
    fn shape(&self) -> u64 {
        self.get().shape()
    }
}

macro_rules! tuples {
    ($(($($name:ident $place:tt),*))*) => {$(
        impl<$($name: Keep),*> Keep for ($($name,)*) {
            fn store(&self, out: &mut Vec<u8>) {
                $(self.$place.store(out);)*
            }
            fn restore(&mut self, from: &mut Source) -> Result<(), Broken> {
                $(self.$place.restore(from)?;)*
                Ok(())
            }
            fn shape(&self) -> u64 {
                shape_of("tuple", &[$(self.$place.shape()),*])
            }
        }
    )*};
}

tuples!((A 0, B 1) (A 0, B 1, C 2));

/// [`Keep`] for a struct, field by field. One that is not named is an error of
/// the compiler; what need not be kept is named after `but`.
#[macro_export]
macro_rules! keep {
    ($name:ident { $($field:ident),* $(,)? } $(but { $($other:ident),* $(,)? })?) => {
        impl $crate::keep::Keep for $name {
            fn store(&self, out: &mut Vec<u8>) {
                let Self { $($field,)* $($($other: _,)*)? } = self;
                $($crate::keep::Keep::store($field, out);)*
            }
            fn restore(
                &mut self,
                from: &mut $crate::keep::Source,
            ) -> Result<(), $crate::keep::Broken> {
                let Self { $($field,)* $($($other: _,)*)? } = self;
                $($crate::keep::Keep::restore($field, from)?;)*
                Ok(())
            }
            fn shape(&self) -> u64 {
                let Self { $($field,)* $($($other: _,)*)? } = self;
                $crate::keep::shape_of(
                    stringify!($name $($field)*),
                    &[$($crate::keep::Keep::shape($field)),*],
                )
            }
        }
    };
}

/// The number of a type by its name and those of its parts.
pub fn shape_of(name: &str, parts: &[u64]) -> u64 {
    let parts: Vec<u8> = parts.iter().flat_map(|part| part.to_le_bytes()).collect();
    sum(&[name.as_bytes(), &parts])
}

/// A number for some bytes, to tell others from them. No protection from
/// somebody who means harm.
pub fn sum(parts: &[&[u8]]) -> u64 {
    let mut sum = 0xCBF2_9CE4_8422_2325u64;
    for part in parts {
        let (eights, rest) = part.as_chunks::<8>();
        let eights = eights.iter().map(|eight| u64::from_le_bytes(*eight));
        let rest = rest.iter().map(|byte| u64::from(*byte));
        for value in eights.chain(rest).chain([part.len() as u64]) {
            sum = (sum ^ value).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            sum ^= sum >> 32;
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Default, PartialEq, Clone)]
    struct Pair {
        first: u16,
        list: Vec<(u8, bool)>,
        scratch: u32,
    }
    keep!(Pair { first, list } but { scratch });

    fn back<T: Keep + Default + PartialEq + std::fmt::Debug>(value: &T) -> usize {
        let mut out = Vec::new();
        value.store(&mut out);
        let mut from = Source(&out);
        assert_eq!(&from.read::<T>().unwrap(), value);
        assert!(from.0.is_empty());
        for length in 0..out.len().min(50) {
            assert_eq!(Source(&out[..length]).read::<T>(), Err(Broken));
        }
        out.len()
    }

    #[test]
    fn what_is_kept_comes_back() {
        let pair = Pair {
            first: 0x1234,
            list: vec![(1, true), (2, false)],
            scratch: 0,
        };
        back(&pair);
        back(&Some(pair.clone()));
        back(&(None::<u8>, -5i32, [1u64, u64::MAX]));
        back(&VecDeque::from([1u8, 2, 3]));
        back(&BTreeMap::from([(vec![1u8], 2u8), (vec![], 3)]));
        assert_eq!(Source(&[2]).read::<bool>(), Err(Broken));
        // A list that says it is longer than anything.
        assert_eq!(Source(&[0xFF; 8]).read::<Vec<u8>>(), Err(Broken));
        // A run whose zeros + others would overflow 32-bit usize.
        let mut overflow = Vec::new();
        4usize.store(&mut overflow);
        u32::MAX.store(&mut overflow);
        1u32.store(&mut overflow);
        assert_eq!(Source(&overflow).read::<Vec<u8>>(), Err(Broken));
    }

    #[test]
    fn another_type_has_another_shape() {
        #[derive(Default)]
        struct Other {
            first: u16,
            list: Vec<(u8, u8)>,
        }
        keep!(Other { first, list });
        let shapes = [
            Pair::default().shape(),
            Other::default().shape(),
            0u16.shape(),
            0i32.shape(),
            [0u8; 3].shape(),
            [0u8; 4].shape(),
            Some(0u16).shape(),
        ];
        for (at, shape) in shapes.iter().enumerate() {
            assert!(!shapes[..at].contains(shape), "{at}");
        }
        let full = Pair {
            first: 7,
            list: vec![(1, true)],
            scratch: 1,
        };
        assert_eq!(full.shape(), shapes[0]);
        assert_eq!(None::<u16>.shape(), shapes[6]);
    }

    #[test]
    fn memory_is_short_where_it_is_zero() {
        assert!(back(&vec![0u8; 1 << 20]) < 32);
        let mut seed = 1u32;
        for length in 0..600 {
            let bytes: Vec<u8> = (0..length)
                .map(|_| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    // Runs of zeros of all lengths up to some tens.
                    if seed >> 28 != 0 {
                        0
                    } else {
                        (seed >> 16) as u8
                    }
                })
                .collect();
            back(&bytes);
        }
        let mut bytes = vec![7u8; 100];
        bytes[40..57].fill(0);
        back(&bytes);
        bytes[99] = 0;
        back(&bytes);
    }

    #[test]
    fn another_byte_or_place_has_another_sum() {
        assert_ne!(sum(&[b"ab", b"c"]), sum(&[b"a", b"bc"]));
        assert_ne!(sum(&[&[0; 8]]), sum(&[&[0; 16]]));
        assert_ne!(sum(&[b"12345678x"]), sum(&[b"12345678y"]));
    }
}
