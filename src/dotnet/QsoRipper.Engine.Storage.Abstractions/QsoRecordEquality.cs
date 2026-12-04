using Google.Protobuf;
using QsoRipper.Domain;

namespace QsoRipper.Engine.Storage;

/// <summary>Compares the complete encoded state of two QSO records.</summary>
public static class QsoRecordEquality
{
    /// <summary>Checks presence, nested values, unknown fields, and exact double bits.</summary>
    public static bool AreEqual(QsoRecord left, QsoRecord right)
    {
        ArgumentNullException.ThrowIfNull(left);
        ArgumentNullException.ThrowIfNull(right);
        return AreMessagesEqual(left, right);
    }

    /// <summary>Compares complete protobuf message state with stable map ordering.</summary>
    public static bool AreMessagesEqual(IMessage left, IMessage right)
    {
        ArgumentNullException.ThrowIfNull(left);
        ArgumentNullException.ThrowIfNull(right);
        return left.Descriptor.FullName == right.Descriptor.FullName &&
            Serialize(left).AsSpan().SequenceEqual(Serialize(right));
    }

    private static byte[] Serialize(IMessage value)
    {
        var bytes = new byte[value.CalculateSize()];
        using var output = new CodedOutputStream(bytes) { Deterministic = true };
        value.WriteTo(output);
        output.CheckNoSpaceLeft();
        return bytes;
    }
}
