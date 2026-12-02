function Remove-CaptureLocalPort {
    param([Parameter(Mandatory)][string]$Name)

    if ($Name -notmatch '^[A-Za-z]:\\') {
        throw 'A capture port must have an absolute local file path as its name.'
    }
    # Remove-PrinterPort interprets backslashes as part of a printer/server name.
    # Pass the full path as data to the local monitor instead.
    if (-not ('CraftCaptureLocalPort' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

public static class CraftCaptureLocalPort
{
    [StructLayout(LayoutKind.Sequential)]
    private struct PrinterDefaults
    {
        public IntPtr DataType;
        public IntPtr DevMode;
        public uint DesiredAccess;
    }

    [DllImport("winspool.drv", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool OpenPrinter(string name, out IntPtr printer, ref PrinterDefaults defaults);

    [DllImport("winspool.drv", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool XcvData(IntPtr printer, string command, byte[] input, uint inputBytes,
        IntPtr output, uint outputBytes, out uint bytesNeeded, out uint status);

    [DllImport("winspool.drv")]
    private static extern bool ClosePrinter(IntPtr printer);

    public static void Remove(string name)
    {
        const uint ServerAccessAdminister = 1;
        var defaults = new PrinterDefaults { DesiredAccess = ServerAccessAdminister };
        if (!OpenPrinter(",XcvMonitor Local Port", out var printer, ref defaults))
            throw new Win32Exception(Marshal.GetLastWin32Error());

        try
        {
            byte[] input = Encoding.Unicode.GetBytes(name + "\0");
            if (!XcvData(printer, "DeletePort", input, (uint)input.Length, IntPtr.Zero, 0, out _, out uint status))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            if (status != 0)
                throw new Win32Exception((int)status);
        }
        finally
        {
            ClosePrinter(printer);
        }
    }
}
'@
    }
    [CraftCaptureLocalPort]::Remove($Name)
}
