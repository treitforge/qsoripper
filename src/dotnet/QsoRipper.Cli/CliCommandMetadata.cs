namespace QsoRipper.Cli;

internal static class CliCommandMetadata
{
    public static bool UsesPrimaryArgument(string? command)
    {
        return command is "lookup" or "stream-lookup" or "cache-check" or "log" or "get" or "update" or "delete" or "restore" or "import" or "import-cabrillo" or "pending-get" or "pending-retry" or "pending-ack";
    }

    public static bool RequiresPrimaryArgument(string? command)
    {
        return UsesPrimaryArgument(command);
    }

    public static bool IsCommandHelp(CliArguments arguments)
    {
        return arguments.Callsign is "HELP" or "-?" or "--HELP"
            || HasHelpArgument(arguments.Command, arguments.RemainingArgs);
    }

    public static bool HasHelpArgument(string command, ReadOnlySpan<string> args)
    {
        for (var i = 0; i < args.Length; i++)
        {
            if (IsQsoValueOption(command, args[i]))
            {
                i++;
            }
            else if (args[i] is "help" or "-?" or "--help")
            {
                return true;
            }
        }

        return false;
    }

    public static bool IsQsoValueOption(string? command, string option)
    {
        if (command == "activation")
        {
            return option is "--notes" or "--operation-id" or "--format" or "--output" or "--from" or "--limit" or "--offset";
        }
        if (command is not ("log" or "update"))
        {
            return false;
        }

        // Consume QSO field values before they can be read as global switches or help.
        return option switch
        {
            "--station" => command == "log",
            "--call" => command == "update",
            "--at" or "--band" or "--mode" or "--rst-sent" or "--rst-rcvd" or "--freq" or "--grid" or "--country" or
            "--comment" or "--notes" or "--name" or "--time-off" or "--tx-power" or "--submode" or
            "--contest-id" or "--serial-sent" or "--serial-rcvd" or "--exchange-sent" or "--exchange-rcvd" or
            "--prop-mode" or "--sat-name" or "--sat-mode" or "--iota" or "--arrl-section" or "--state" or
            "--worked-county" or "--skcc" or "--cq-zone" or "--worked-site" or
            "--pota-ref" or "--sota-ref" or "--my-pota-ref" or "--my-sota-ref" => true,
            _ => false,
        };
    }
}
