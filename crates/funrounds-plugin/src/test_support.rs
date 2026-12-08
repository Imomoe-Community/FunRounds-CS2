// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{mem::MaybeUninit, slice};

pub(crate) fn init_plugify_strings() {
    plugify::string::init_construct_string(test_construct_string as *const () as usize);
    plugify::string::init_destroy_string(test_destroy_string as *const () as usize);
    plugify::string::init_get_string_data(test_get_string_data as *const () as usize);
    plugify::string::init_get_string_length(test_get_string_length as *const () as usize);
    plugify::string::init_assign_string(test_assign_string as *const () as usize);
}

pub(crate) fn init_plugify_int32_vectors() {
    plugify::vector::init_construct_vector_int32(test_construct_vector::<i32> as *const () as usize);
    plugify::vector::init_destroy_vector_int32(test_destroy_vector::<i32> as *const () as usize);
    plugify::vector::init_get_vector_size_int32(test_get_vector_size::<i32> as *const () as usize);
    plugify::vector::init_get_vector_data_int32(test_get_vector_data::<i32> as *const () as usize);
}

pub(crate) fn init_plugify_string_vectors() {
    plugify::vector::init_construct_vector_string(test_construct_vector::<plugify::Str> as *const () as usize);
    plugify::vector::init_destroy_vector_string(test_destroy_vector::<plugify::Str> as *const () as usize);
    plugify::vector::init_get_vector_size_string(test_get_vector_size::<plugify::Str> as *const () as usize);
    plugify::vector::init_get_vector_data_string(test_get_vector_data::<plugify::Str> as *const () as usize);
}

pub(crate) fn init_plugify_uint64_vectors() {
    plugify::vector::init_construct_vector_uint64(test_construct_vector::<u64> as *const () as usize);
    plugify::vector::init_destroy_vector_uint64(test_destroy_vector::<u64> as *const () as usize);
    plugify::vector::init_get_vector_size_uint64(test_get_vector_size::<u64> as *const () as usize);
    plugify::vector::init_get_vector_data_uint64(test_get_vector_data::<u64> as *const () as usize);
}

pub(crate) fn init_plugify_variants() {
    plugify::variant::init_destroy_variant(test_destroy_variant as *const () as usize);
    plugify::vector::init_construct_vector_variant(test_construct_vector::<plugify::Var> as *const () as usize);
    plugify::vector::init_destroy_vector_variant(test_destroy_vector::<plugify::Var> as *const () as usize);
}

unsafe extern "C" fn test_destroy_variant(value: *mut plugify::Var) {
    // SAFETY: the mock receives a live repr(C) Var. Its first field is the
    // tagged payload, which owns a Str only for the String variant used here.
    match unsafe { (*value).current() } {
        plugify::variant::Type::String => unsafe { std::ptr::drop_in_place(value.cast::<plugify::Str>()) },
        plugify::variant::Type::Invalid | plugify::variant::Type::Vector3 => (),
        other => panic!("unhandled test variant {other:?}"),
    }
    unsafe { value.write(plugify::Var::default()) };
}

unsafe extern "C" fn test_construct_vector<T: Clone + plugify::vector::ArrOps>(data: *const T, size: usize) -> plugify::Arr<T> {
    let values = if size == 0 {
        Vec::new()
    } else {
        // SAFETY: Plugify's constructor contract supplies a readable element range.
        unsafe { slice::from_raw_parts(data, size) }.to_vec()
    };
    let mut values = std::mem::ManuallyDrop::new(values);
    let begin = values.as_mut_ptr() as usize;
    let end = begin + values.len() * std::mem::size_of::<T>();
    let capacity = begin + values.capacity() * std::mem::size_of::<T>();
    let mut vector = MaybeUninit::<plugify::Arr<T>>::uninit();
    // SAFETY: Plugify's Arr is repr(C) with three usize pointer fields followed by
    // a zero-sized marker. This mirrors the dependency's layout contract.
    unsafe {
        let fields = vector.as_mut_ptr().cast::<usize>();
        fields.write(begin);
        fields.add(1).write(end);
        fields.add(2).write(capacity);
        vector.assume_init()
    }
}

unsafe extern "C" fn test_destroy_vector<T: plugify::vector::ArrOps>(vector: *mut plugify::Arr<T>) {
    // SAFETY: The vector was constructed by test_construct_vector.
    unsafe {
        let fields = vector.cast::<usize>();
        let begin = *fields;
        let end = *fields.add(1);
        let capacity = *fields.add(2);
        if begin != 0 {
            let length = (end - begin) / std::mem::size_of::<T>();
            let capacity = (capacity - begin) / std::mem::size_of::<T>();
            drop(Vec::from_raw_parts(begin as *mut T, length, capacity));
        }
        fields.write(0);
        fields.add(1).write(0);
        fields.add(2).write(0);
    }
}

unsafe extern "C" fn test_get_vector_size<T: plugify::vector::ArrOps>(vector: *const plugify::Arr<T>) -> usize {
    // SAFETY: The vector uses the three-pointer Arr layout initialized above.
    unsafe {
        let fields = vector.cast::<usize>();
        (*fields.add(1) - *fields) / std::mem::size_of::<T>()
    }
}

unsafe extern "C" fn test_get_vector_data<T: plugify::vector::ArrOps>(vector: *const plugify::Arr<T>) -> *mut T {
    // SAFETY: The vector uses the three-pointer Arr layout initialized above.
    unsafe { *vector.cast::<usize>() as *mut T }
}

unsafe extern "C" fn test_construct_string(data: *const u8, size: usize) -> plugify::Str {
    let bytes = if size == 0 {
        Vec::new()
    } else {
        // SAFETY: Plugify's constructor contract supplies a readable byte range.
        unsafe { slice::from_raw_parts(data, size) }.to_vec()
    };
    let mut value = MaybeUninit::<plugify::Str>::uninit();
    // SAFETY: Plugify's repr(C) Str is exactly three usize fields, guarded by its
    // own compile-time size assertion. The allocation is transferred to its Drop.
    unsafe {
        store_bytes(value.as_mut_ptr(), bytes);
        value.assume_init()
    }
}

unsafe extern "C" fn test_destroy_string(value: *mut plugify::Str) {
    // SAFETY: The value was initialized by test_construct_string.
    unsafe {
        drop(read_bytes(value));
        clear_fields(value);
    }
}

unsafe extern "C" fn test_get_string_data(value: *const plugify::Str) -> *mut u8 {
    // SAFETY: The value follows the three-usize layout initialized above.
    unsafe { *value.cast::<usize>() as *mut u8 }
}

unsafe extern "C" fn test_get_string_length(value: *const plugify::Str) -> usize {
    // SAFETY: The value follows the three-usize layout initialized above.
    unsafe { *value.cast::<usize>().add(1) }
}

unsafe extern "C" fn test_assign_string(value: *mut plugify::Str, data: *const u8, size: usize) {
    // SAFETY: The value was initialized by test_construct_string and Plugify's
    // assignment contract supplies a readable byte range.
    let mut bytes = unsafe { read_bytes(value) };
    bytes.clear();
    if size != 0 {
        // SAFETY: Plugify's assignment contract supplies a readable byte range.
        bytes.extend_from_slice(unsafe { slice::from_raw_parts(data, size) });
    }
    // SAFETY: The target is a valid Str object and owns the allocation just read.
    unsafe { store_bytes(value, bytes) };
}

unsafe fn read_bytes(value: *mut plugify::Str) -> Vec<u8> {
    let fields = value.cast::<usize>();
    // SAFETY: The value has the repr(C) three-usize layout initialized above.
    let (pointer, length, capacity) = unsafe { (*fields, *fields.add(1), *fields.add(2)) };
    if capacity == 0 {
        Vec::new()
    } else {
        // SAFETY: This allocation was transferred from a Vec in store_bytes.
        unsafe { Vec::from_raw_parts(pointer as *mut u8, length, capacity) }
    }
}

unsafe fn store_bytes(value: *mut plugify::Str, mut bytes: Vec<u8>) {
    let fields = value.cast::<usize>();
    // SAFETY: The value has the repr(C) three-usize layout guaranteed by Str.
    unsafe {
        fields.write(bytes.as_mut_ptr() as usize);
        fields.add(1).write(bytes.len());
        fields.add(2).write(bytes.capacity());
    }
    std::mem::forget(bytes);
}

unsafe fn clear_fields(value: *mut plugify::Str) {
    let fields = value.cast::<usize>();
    // SAFETY: The value has the repr(C) three-usize layout guaranteed by Str.
    unsafe {
        fields.write(0);
        fields.add(1).write(0);
        fields.add(2).write(0);
    }
}
