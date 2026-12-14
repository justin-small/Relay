"""A copy of a diarization GGUF with another streaming chunk, which sets how long after speech its turns arrive.
`chunked.py <chunk frames of 80 ms> <source> <target>` (needs gguf)."""

import sys

from gguf import GGUFReader, GGUFValueType, GGUFWriter

chunk, source, target = int(sys.argv[1]), sys.argv[2], sys.argv[3]
reader = GGUFReader(source)
writer = GGUFWriter(target, reader.fields["general.architecture"].contents())
for name, field in reader.fields.items():
    if name.startswith("GGUF.") or name == "general.architecture":
        continue
    kind = field.types[0]
    writer.add_key_value(name, field.contents(), kind, sub_type=field.types[-1] if kind == GGUFValueType.ARRAY else None)
writer.add_uint32("parakeet.diar.chunk_len", chunk)
for tensor in reader.tensors:
    writer.add_tensor(tensor.name, tensor.data, raw_shape=tensor.data.shape, raw_dtype=tensor.tensor_type)
writer.write_header_to_file()
writer.write_kv_data_to_file()
writer.write_tensors_to_file()
writer.close()
