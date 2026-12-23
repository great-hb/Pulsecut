// Compiler attributes that .NET Framework does not include.
namespace System.Runtime.CompilerServices
{
    internal static class IsExternalInit { }
}
namespace System.Diagnostics.CodeAnalysis
{
    [AttributeUsage(AttributeTargets.Parameter)]
    internal sealed class NotNullWhenAttribute : Attribute
    {
        public NotNullWhenAttribute(bool returnValue) { }
    }
}
