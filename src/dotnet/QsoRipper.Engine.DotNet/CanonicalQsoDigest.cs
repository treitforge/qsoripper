using System.Security.Cryptography;
using System.Text;
using Google.Protobuf;
using QsoRipper.Domain;

namespace QsoRipper.Engine.DotNet;

// The journal is shared by both engines, so the digest cannot depend on
// protobuf field or map iteration order.
internal static class CanonicalQsoDigest
{
    private static readonly byte[] Prefix = Encoding.ASCII.GetBytes("qsoripper-log-once-v1\0");

    internal static byte[] Compute(QsoRecord qso, bool syncToQrz, bool syncToLotw)
    {
        ArgumentNullException.ThrowIfNull(qso);
        // Prost discards unknown fields; use the same known-field view here.
        var known = QsoRecord.Parser.WithDiscardUnknownFields(true).ParseFrom(qso.ToByteArray());
        var canonical = Canonicalize(known.ToByteArray(), isQso: true);
        using var stream = new MemoryStream();
        stream.Write(Prefix);
        stream.Write(canonical);
        stream.WriteByte(syncToQrz ? (byte)1 : (byte)0);
        stream.WriteByte(syncToLotw ? (byte)1 : (byte)0);
        return SHA256.HashData(stream.ToArray());
    }

    private static byte[] Canonicalize(ReadOnlySpan<byte> bytes, bool isQso)
    {
        var fields = new List<(ulong Tag, byte[] Data, byte[]? SortKey)>();
        var offset = 0;
        while (offset < bytes.Length)
        {
            var tag = ReadVarint(bytes, ref offset);
            var field = tag >> 3;
            var wire = tag & 7;
            using var output = new MemoryStream();
            byte[]? sortKey = null;
            WriteVarint(output, tag);
            switch (wire)
            {
                case 0:
                    WriteVarint(output, ReadVarint(bytes, ref offset));
                    break;
                case 1:
                    CopyFixed(bytes, ref offset, output, 8);
                    break;
                case 2:
                    var length = checked((int)ReadVarint(bytes, ref offset));
                    if (length > bytes.Length - offset)
                    {
                        throw new InvalidDataException("Invalid protobuf length.");
                    }
                    var payload = bytes.Slice(offset, length);
                    offset += length;
                    byte[] value;
                    if (isQso && field == 80)
                    {
                        value = CanonicalizeMapEntry(payload);
                        sortKey = value;
                    }
                    else if (isQso && field is 12 or 17 or 18 or 20 or 21 or 36 or 37 or 70 or 71 or 73 or 120 or 121)
                    {
                        value = Canonicalize(payload, isQso: false);
                    }
                    else
                    {
                        value = payload.ToArray();
                    }
                    WriteVarint(output, (ulong)value.Length);
                    output.Write(value);
                    break;
                case 5:
                    CopyFixed(bytes, ref offset, output, 4);
                    break;
                default:
                    throw new InvalidDataException("Unsupported protobuf wire type.");
            }
            var data = output.ToArray();
            fields.Add((tag, data, sortKey));
        }

        // Stable ordering keeps repeated park references in the submitted order.
        // Only map entries have a secondary sort key.
        using var result = new MemoryStream();
        foreach (var (_, data, _) in fields.OrderBy(f => f.Tag)
            .ThenBy(f => f.SortKey, Comparer<byte[]?>.Create((a, b) => a.AsSpan().SequenceCompareTo(b))))
        {
            result.Write(data);
        }
        return result.ToArray();
    }

    private static byte[] CanonicalizeMapEntry(ReadOnlySpan<byte> bytes)
    {
        byte[] key = [];
        byte[] value = [];
        var offset = 0;
        while (offset < bytes.Length)
        {
            var tag = ReadVarint(bytes, ref offset);
            if (tag is not (10 or 18))
            {
                throw new InvalidDataException("Invalid protobuf map entry.");
            }
            var length = checked((int)ReadVarint(bytes, ref offset));
            if (length > bytes.Length - offset)
            {
                throw new InvalidDataException("Invalid protobuf map length.");
            }
            if (tag == 10)
            {
                key = bytes.Slice(offset, length).ToArray();
            }
            else
            {
                value = bytes.Slice(offset, length).ToArray();
            }
            offset += length;
        }
        using var result = new MemoryStream();
        WriteVarint(result, 10);
        WriteVarint(result, (ulong)key.Length);
        result.Write(key);
        WriteVarint(result, 18);
        WriteVarint(result, (ulong)value.Length);
        result.Write(value);
        return result.ToArray();
    }

    private static ulong ReadVarint(ReadOnlySpan<byte> bytes, ref int offset)
    {
        ulong value = 0;
        for (var shift = 0; shift < 64; shift += 7)
        {
            if (offset >= bytes.Length)
            {
                throw new InvalidDataException("Invalid protobuf varint.");
            }
            var next = bytes[offset++];
            value |= (ulong)(next & 127) << shift;
            if ((next & 128) == 0)
            {
                return value;
            }
        }
        throw new InvalidDataException("Invalid protobuf varint.");
    }

    private static void WriteVarint(Stream stream, ulong value)
    {
        while (value >= 128)
        {
            stream.WriteByte((byte)((value & 127) | 128));
            value >>= 7;
        }
        stream.WriteByte((byte)value);
    }

    private static void CopyFixed(ReadOnlySpan<byte> input, ref int offset, Stream output, int length)
    {
        if (length > input.Length - offset)
        {
            throw new InvalidDataException("Invalid protobuf fixed field.");
        }
        output.Write(input.Slice(offset, length));
        offset += length;
    }
}
