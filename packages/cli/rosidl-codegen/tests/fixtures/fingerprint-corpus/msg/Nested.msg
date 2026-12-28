# Nested-struct emission (element_struct_name paths in the C/Rust arms).
Shapes    one
Shapes[]  many
# Fixed arrays of non-Copy elements, past the 32 where `Default` stops being
# derived (GitHub #8025): a nested message, and a bounded string.
Cell[40]       grid
Cell[2]        pair
string<=8[33]  labels
